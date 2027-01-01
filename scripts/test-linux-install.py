"""Launch and close the installed Ubuntu package on a disposable xvfb-run display."""
from contextlib import closing
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import time


def check(ok, why):
    if not ok:
        raise RuntimeError(why)


def request_close(display, app):
    # Request a normal window-manager close only on this private Xvfb display.
    # The test has one top-level app and never connects to any host display.
    import ctypes as c
    lib=c.CDLL('libX11.so.6')
    pointer,window=c.c_void_p,c.c_ulong
    ref=c.POINTER
    def fn(name,result,*arguments):
        f=getattr(lib,name)
        f.restype=result
        f.argtypes=list(arguments)
        return f
    open_display=fn('XOpenDisplay',pointer,c.c_char_p)
    close_display=fn('XCloseDisplay',c.c_int,pointer)
    default_root=fn('XDefaultRootWindow',window,pointer)
    query=fn('XQueryTree',c.c_int,pointer,window,ref(window),ref(window),ref(ref(window)),ref(c.c_uint))
    fetch=fn('XFetchName',c.c_int,pointer,window,ref(c.c_char_p))
    protocols=fn('XGetWMProtocols',c.c_int,pointer,window,ref(ref(window)),ref(c.c_int))
    atom=fn('XInternAtom',window,pointer,c.c_char_p,c.c_int)
    free=fn('XFree',c.c_int,pointer)
    sync=fn('XSync',c.c_int,pointer,c.c_int)
    class ClientMessage(c.Structure):
        _fields_=[('type',c.c_int),('serial',c.c_ulong),('send_event',c.c_int),
                  ('display',pointer),('window',window),('message_type',window),
                  ('format',c.c_int),('data',c.c_long*5)]
    class XEvent(c.Union):
        _fields_=[('client',ClientMessage),('padding',c.c_long*24)]
    send=fn('XSendEvent',c.c_int,pointer,window,c.c_int,c.c_long,ref(XEvent))
    d=open_display(display.encode('ascii'))
    check(d,'Private display unavailable')
    try:
        def find():
            root=window()
            parent=window()
            children=ref(window)()
            count=c.c_uint()
            check(query(d,default_root(d),c.byref(root),c.byref(parent),c.byref(children),c.byref(count)),
                  'Could not list private windows')
            matches=[]
            try:
                for i in range(count.value):
                    win=children[i]
                    title=c.c_char_p()
                    if fetch(d,win,c.byref(title)) and title:
                        try:
                            if title.value in (b'Agent Harness Desktop',b'Agent Harness'):
                                matches.append(win)
                        finally:
                            free(title)
            finally:
                if children:
                    free(children)
            check(len(matches)<=1,'More than one application window')
            return matches[0] if matches else None
        for _ in range(90):
            target=find()
            if target is not None or app.poll() is not None:
                break
            time.sleep(.2)
        check(target and app.poll() is None,'Application window unavailable on private display')
        time.sleep(5)
        check(find()==target and app.poll() is None,'Desktop did not remain open')
        delete=atom(d,b'WM_DELETE_WINDOW',1)
        message=atom(d,b'WM_PROTOCOLS',1)
        offered=ref(window)()
        count=c.c_int()
        check(protocols(d,target,c.byref(offered),c.byref(count)) and offered,'No window protocols')
        try:
            check(delete and message and delete in offered[:count.value], 'Close unsupported')
        finally:
            free(offered)
        event=XEvent()
        event.client.type=33
        event.client.display=d
        event.client.window=target
        event.client.message_type=message
        event.client.format=32
        event.client.data[0]=delete
        event.client.data[1]=0
        check(send(d,target,0,0,c.byref(event)), 'Could not request close')
        sync(d,0)
        check(app.wait(timeout=18)==0,'Application exited with an error')
        check(find() is None,'Window still present')
        print('Private Xvfb WM_DELETE_WINDOW accepted, application exit 0 and window closed')
    finally:
        close_display(d)



def main():
    image = Path('/usr/bin/agent-harness-desktop')
    check(sys.argv[1:] == [str(image)] and image.resolve(strict=True) == image
          and image.stat().st_uid == 0 and os.geteuid() != 0, 'Expected the installed desktop and a normal user')
    display = os.environ.get('DISPLAY', '')
    check(re.fullmatch(r':[1-9][0-9]{0,4}', display), 'Run this check under xvfb-run -a')
    pid = int(Path('/tmp/.X' + display[1:] + '-lock').read_text().strip())
    server = Path('/proc') / str(pid)
    check(server.stat().st_uid == os.getuid() and (server / 'exe').resolve() == Path('/usr/bin/Xvfb')
          and display.encode() in (server / 'cmdline').read_bytes().split(b'\0'),
          'Expected a disposable Xvfb session')
    with tempfile.TemporaryDirectory(prefix='desktop-ci-') as temp:
        root = Path(temp)
        env = dict(HOME=temp, PATH='/usr/bin:/bin', LANG='C.UTF-8', XDG_RUNTIME_DIR=temp,
                   XDG_CONFIG_HOME=temp+'/config', XDG_CACHE_HOME=temp+'/cache',
                   XDG_DATA_HOME=temp+'/data', XDG_STATE_HOME=temp+'/state',
                   DISPLAY=display, XAUTHORITY=os.environ['XAUTHORITY'], GDK_BACKEND='x11',
                   GSETTINGS_BACKEND='memory', XDG_SESSION_TYPE='x11', LIBGL_ALWAYS_SOFTWARE='1')
        db = root / 'data/dev.agentharness.universal/desktop/chats.sqlite3'
        for attempt in ('first launch', 'reopen'):
            app = subprocess.Popen([image], cwd=root, env=env, start_new_session=True)
            try:
                request_close(display, app)
            finally:
                if app.poll() is None:
                    app.terminate()
                    try:
                        app.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        app.kill()
                        app.wait(timeout=5)
            check(db.is_file() and db.resolve() == db, 'Missing disposable desktop database')
            with closing(sqlite3.connect(db.as_uri()+'?mode=ro', uri=True)) as connection:
                check(connection.execute('pragma integrity_check').fetchall() == [('ok',)]
                      and connection.execute('pragma foreign_key_check').fetchall() == []
                      and connection.execute('SELECT id,folder FROM projects').fetchall() == [('local', '')]
                      and connection.execute('SELECT count(*) FROM messages').fetchone() == (0,),
                      'Unexpected state after ' + attempt)
            print('Verified local profile integrity after', attempt)


if __name__ == '__main__':
    main()

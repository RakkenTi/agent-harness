'use strict'
;(()=>{
  const $=id=>document.getElementById(id)
  if(location.protocol!=='file:'){
    $('status').textContent='Open the extracted index.html as a local file to use this workspace.'
    $('add').disabled=true
    return
  }
  const catalog={
    studio:['Studio','Scenes, models, media, render history and feedback.','studio'],
    voice:['Voice','Cast characters, plan cues and review existing takes.','voice-studio'],
    meshy:['Meshy','Plan prototype costs and review local 3D results.','meshy-prototypes'],
    wiki:['Game Wiki','Edit private drafts and review a local site export.','wiki']
  }
  const tools=document.body.dataset.tools.split(' ')
  const frames=new Map(), buttons=new Map([['home',$('home')]])
  let records=[],dirty=false,loading=false,homeScroll=0
  function make(tag,text){
    const el=document.createElement(tag)
    if(text!==undefined)el.textContent=text
    return el
  }
  function button(text,onclick){
    const b=make('button',text)
    b.onclick=onclick
    return b
  }
  function activate(id,view){
    const home=id==='home', main=document.querySelector('main')
    if(!$('overview').hidden)homeScroll=main.scrollTop
    $('overview').hidden=!home
    $('panels').hidden=home
    if(!home && !frames.has(id)){
      const [name,,dir]=catalog[id], frame=make('iframe')
      frame.title=name
      // These are trusted, fixed local tools. Local scripts and styles require
      // their original file origin. Selected documents are never frame sources.
      frame.sandbox='allow-same-origin allow-scripts allow-downloads allow-modals'
      frame.referrerPolicy='no-referrer'
      frame.src=dir+'/index.html'+(view?'#'+view:'')
      frames.set(id,frame)
      $('panels').append(frame)
    } else if(view)frames.get(id).contentWindow.postMessage('creative-view/1/'+view,'*')
    for(const [key,frame] of frames) {
      if(key!==id && !frame.hidden)frame.contentWindow.postMessage('creative-pause/1','*')
      frame.hidden=key!==id
    }
    for(const [key,b] of buttons)b.setAttribute('aria-pressed',String(key===id))
    main.scrollTop=home?homeScroll:0
    buttons.get(id).focus()
  }
  $('home').onclick=()=>activate('home')
  for(const id of tools) {
    const [name,hint]=catalog[id], launch=()=>activate(id)
    const tab=button(name,launch),card=button('',launch)
    buttons.set(id,tab)
    $('tools').append(tab)
    if(id==='studio'){
      $('review').hidden=false
      for(const [view,title,detail] of [
        ['scenes','Scenes','Editor reports, playtests and render history'],
        ['mesh','Models','OBJ or GLB, animation and materials'],
        ['media','Media','Images, video, audio and HTML text'],
        ['interactive','Interactive','Godot scenes, particles, shaders and web controls'],
        ['review','Feedback','Review and export a batch of notes']
      ]){
        const jump=button('',()=>activate(id,view))
        jump.append(make('strong',title),make('small',detail))
        $('views').append(jump)
      }
      continue
    }
    card.append(make('strong',name),make('small',hint))
    $('cards').append(card)
    if(id==='voice'||id==='meshy'){
      $('adapters').hidden=false
      const line=make('div'), desc=make('div'), guide=make('a','Read guide')
      line.className='record'
      const command=id==='voice'?'voice-studio/elevenlabs.py review "cue.json"':'meshy-prototypes/adapter.py inspect "proposal.json"'
      desc.append(make('strong',id==='voice'?'ElevenLabs':'Meshy'),make('small','python -I -B '+command))
      guide.href=catalog[id][2]+'/README.md'
      guide.target='_blank'
      guide.rel='noopener noreferrer'
      guide.setAttribute('aria-label','Read provider guide · '+name)
      line.append(desc,guide)
      $('adapters').append(line)
    }
  }
  for(const editor of document.body.dataset.editors.split(' ').filter(Boolean)){
    $('editors').hidden=false
    const [name,folder,archive,hint]=editor==='blender'
      ? ['Blender','blender-live','agent_scene_bridge.zip','Install the ZIP from Preferences → Get Extensions → Install from Disk. Open N → Scene Bridge in the viewport. Export a scene report or review a background preview.']
      : ['Godot','godot-live','agent_scene.zip','Extract the ZIP into the project and enable Agent Scene in Project Settings → Plugins. In the dock, inspect a saved scene and export JSON or review a playtest.']
    const line=make('div'),desc=make('div'),guide=make('a','Read guide'),zip=make('a','Save add-on ZIP')
    line.className='record'
    desc.append(make('strong',name),make('small',hint))
    guide.href=folder+'/README.md'
    guide.target='_blank'
    guide.rel='noopener noreferrer'
    zip.href=folder+'/'+archive
    zip.download=archive
    for(const link of [guide,zip])link.setAttribute('aria-label',link.textContent+' · '+name)
    line.append(desc,guide,zip)
    $('editors').append(line)
  }
  if(tools.includes('studio')&&$('editors').hidden){
    const hint=make('details')
    hint.append(make('summary','Using Blender or Godot?'),
      make('p','The editor add-ons are separate. With Scene Bridge in Blender, export a scene report. With Agent Scene in Godot, inspect a saved scene and export JSON. Choose Scenes above and open the report. Review any proposed edits back in the original editor.'))
    $('review').append(hint)
  }
  function status(message,error=false){
    $('status').textContent=message
    $('status').classList.toggle('error',error)
  }
  function download(name,raw) {
    const link=make('a')
    link.href=URL.createObjectURL(new Blob([raw],{type:'application/json'}))
    link.download=name
    link.click()
    setTimeout(()=>URL.revokeObjectURL(link.href),30000)
    status('Download requested. Check your saved file before leaving.')
  }
  function table(){
    $('save').disabled=loading||!records.length
    $('add').disabled=loading
    $('records').replaceChildren(...records.map((r,i)=>{
      const line=make('div'),desc=make('div')
      line.className='record'
      desc.append(make('strong',r.label),make('small',r.count+' '+r.key+' · '+r.bytes+' bytes · SHA-256 '+r.sha256.slice(0,16)))
      desc.title=r.sha256
      const file=button('Save file',()=>download('document-'+r.sha256.slice(0,16)+'.json',r.raw))
      const remove=button('Remove',()=>{
        records.splice(i,1)
        dirty=records.length>0
        table()
        status('Removed from the set. Original file unchanged.')
      })
      remove.disabled=loading
      for(const b of [file,remove])b.setAttribute('aria-label',b.textContent+' · '+r.label+' '+(i+1))
      line.append(desc,file)
      if(tools.includes(r.tool))line.append(button('Go to '+catalog[r.tool][0],()=>activate(r.tool)))
      line.append(remove)
      return line
    }))
  }
  $('add').onclick=()=>$('files').click()
  $('files').onchange=async()=>{
    const files=Array.from($('files').files)
    $('files').value=''
    if(!files.length || loading)return
    loading=true
    table()
    status('Checking local JSON…')
    try{
      const next=await ReviewSet.collect(records,files)
      const n=next.length-records.length
      dirty ||= n>0
      records=next
      status(n+' added · '+records.length+' in set. Identical files appear once.')
    }catch(e){status(e.message,true)}
    finally{loading=false;table()}
  }
  $('save').onclick=()=>{
    try{download('private-review-set.json',ReviewSet.pack(records));dirty=false}
    catch(e){status(e.message,true)}
  }
  window.addEventListener('beforeunload',e=>{
    if(dirty || loading){e.preventDefault();e.returnValue=true}
  })
})()

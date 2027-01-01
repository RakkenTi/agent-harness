'use strict'
;(() => {
  const $ = id => document.getElementById(id)
  const api = window.sceneReview
  const reports = new Map(), notes = [], drafts = new Map()
  let active, selected, before, delta
  const excluded=new WeakSet(), unsaved=new WeakSet()
  function make(tag,text) {
    const el = document.createElement(tag)
    if(text!=null) el.textContent=text
    return el
  }
  function notice(message,error=false) {
    $('status').textContent=message
    $('status').classList.toggle('error',error===true)
  }
  function option(select,label,value) {
    select.add(new Option(label,value))
  }
  function download(name,data) {
    const a=make('a')
    a.href=URL.createObjectURL(new Blob([JSON.stringify(data,null,2)],{type:'application/json'}))
    a.download=name
    a.click()
    setTimeout(()=>URL.revokeObjectURL(a.href),30000)
    notice('Download requested. Check your saved file before closing Studio.')
  }
  function row(root,title,body,remove) {
    const div=make('div'), text=make('div'), del=make('button','Remove')
    div.className='entry'
    text.append(make('strong',title),make('p',body))
    del.onclick=remove
    del.setAttribute('aria-label','Remove '+title)
    div.append(text,del)
    root.append(div)
  }
  function included(note){return !excluded.has(note)}
  const groupKey=note=>note.sha256||note.reportSha256||''
  const entries=new WeakMap()
  function refreshGroups(){
    const selector=$('noteGroup'),value=selector.value,seen=new Set()
    selector.replaceChildren()
    option(selector,'All versions','')
    for(const note of notes){
      const key=groupKey(note)
      if(!key||seen.has(key))continue
      seen.add(key)
      option(selector,(note.name||note.scene)+' · '+key.slice(0,12),key)
    }
    selector.value=seen.has(value)?value:''
    $('noteGroups').hidden=!seen.size
    filterGroup()
  }
  function filterGroup(){
    const value=$('noteGroup').value
    for(const note of notes)entries.get(note).hidden=!!value&&value!==groupKey(note)
    $('includeGroup').disabled=$('excludeGroup').disabled=!value
  }
  $('noteGroup').onchange=filterGroup
  for(const [id,checked] of [['includeGroup',true],['excludeGroup',false]]){
    $(id).onclick=()=>{
      for(const note of notes)if(groupKey(note)===$('noteGroup').value){
        checked?excluded.delete(note):excluded.add(note)
        entries.get(note).querySelector('input').checked=checked
      }
      showNotes()
    }
  }
  let exporting=false
  $('saveGroups').onclick=async()=>{
    if(exporting)return
    const groups=new Map(),snapshots=new Map()
    for(const note of notes.filter(included)){
      const key=groupKey(note)
      if(!key){notice('Uncheck notes without a version hash to group this batch.',true);return}
      if(!groups.has(key))groups.set(key,[])
      groups.get(key).push({...note,text:note.text.trim()})
      snapshots.set(note,note.text)
    }
    if(groups.size>24){notice('Select at most 24 versions for a review set.',true);return}
    exporting=true
    showNotes()
    try{
      const documents=[]
      for(const group of groups.values()){
        const raw=JSON.stringify({format:'agent-feedback/1',notes:group})
        const bytes=new TextEncoder().encode(raw)
        if(bytes.length>2*1024*1024)throw Error('Choose fewer notes per version.')
        const sha256=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),b=>b.toString(16).padStart(2,'0')).join('')
        documents.push({raw,sha256})
      }
      if(notes.filter(included).length!==snapshots.size||notes.some(n=>included(n)&&snapshots.get(n)!==n.text))
        throw Error('Selection or wording changed. Check the notes and export again.')
      download('studio-versions.json',{format:'creative-set/1',documents})
      for(const note of snapshots.keys())unsaved.delete(note)
    }catch(error){notice(error.message,true)}
    finally{exporting=false;showNotes()}
  }
  function showNotes() {
    const batch=notes.filter(included)
    const empty=batch.some(note=>!note.text.trim())
    $('count').textContent=notes.length
    $('allNotes').disabled=!notes.length
    $('allNotes').checked=!!notes.length&&batch.length===notes.length
    $('allNotes').indeterminate=!!batch.length&&batch.length<notes.length
    $('noteTotal').textContent=empty?'Fill or uncheck empty notes.':batch.length+' of '+notes.length+' selected'
    $('saveNotes').disabled=!batch.length||empty
    $('saveGroups').disabled=exporting||!batch.length||empty
  }
  $('allNotes').onchange=()=>{
    const checked=$('allNotes').checked
    for(const note of notes)checked?excluded.delete(note):excluded.add(note)
    for(const input of $('notes').querySelectorAll('input'))input.checked=checked
    showNotes()
  }
  function appendNote(note){
    const parts=[note.scene||note.name,note.target]
    if(note.frame!=null)parts.push('Frame '+note.frame)
    if(note.time!=null)parts.push(note.time.toFixed(3)+' s')
    if(note.x!=null)parts.push(Math.round(note.x*100)+'%, '+Math.round(note.y*100)+'%')
    parts.push(note.sha256?.slice(0,10)||'No hash')
    const title=parts.filter(Boolean).join(' · ')
    const entry=make('div'),pick=make('input'),body=make('div'),edit=make('textarea',note.text),remove=make('button','Remove')
    entry.className='entry'
    pick.type='checkbox'
    pick.checked=true
    pick.setAttribute('aria-label','Include '+title)
    pick.onchange=()=>{
      pick.checked?excluded.delete(note):excluded.add(note)
      showNotes()
    }
    edit.rows=2
    edit.maxLength=2000
    edit.setAttribute('aria-label','Feedback for '+title)
    edit.oninput=()=>{
      note.text=edit.value
      unsaved.add(note)
      showNotes()
    }
    remove.setAttribute('aria-label','Remove '+title)
    remove.onclick=()=>{
      notes.splice(notes.indexOf(note),1)
      const next=entry.nextElementSibling||entry.previousElementSibling
      entry.remove()
      refreshGroups()
      showNotes()
      ;(next?.querySelector('input')||$('review')).focus()
    }
    body.append(make('strong',title),edit)
    entry.append(pick,body,remove)
    $('notes').append(entry)
    entries.set(note,entry)
    refreshGroups()
  }
  function annotate(note) {
    if(notes.length>=300) throw Error('Export your batch before adding additional notes. Maximum 300.')
    const copy={...note}
    notes.push(copy)
    unsaved.add(copy)
    appendNote(copy)
    showNotes()
  }
  $('saveNotes').onclick=()=>{
    const batch=notes.filter(included)
    download('studio-feedback.json',{format:'agent-feedback/1',notes:batch.map(note=>({...note,text:note.text.trim()}))})
    for(const note of batch)unsaved.delete(note)
  }
  const media=window.mediaReview.mount($('mediaPanel'),{annotate,notice})
  const interactive=window.interactiveReview.mount({annotate,notice,showReport(report){
    if(!reports.has(report.sha)){
      if(reports.size>=12){notice('Close a report in Scenes before opening another.',true);return}
      reports.set(report.sha,report)
    }
    show('scenes')
    display(report.sha)
    notice('Linked playtest opened. Return to Interactive to resume the study.')
  }})
  if(parent!==window)window.addEventListener('message',event=>{
    if(event.source!==parent)return
    if(event.data==='creative-pause/1'){
      media.pause()
      interactive.pause()
      pauseMotion()
    }
    for(const id of views)if(event.data==='creative-view/1/'+id)show(id)
  })
  function show(id) {
    for(const [key,panel] of [['scenes','scenePanel'],['mesh','meshPanel'],['media','mediaPanel'],['interactive','interactivePanel'],['review','feedbackPanel']]){
      $(key).setAttribute('aria-pressed',String(key===id))
      $(panel).hidden=key!==id
    }
    if(id!=='media') media.pause()
    if(id!=='interactive') interactive.pause()
    if(id!=='mesh') pauseMotion()
  }
  const views=['scenes','mesh','media','interactive','review']
  for(const id of views) $(id).onclick=()=>show(id)
  $('toMedia').onclick=()=>show('media')
  $('open').onclick=$('reportOpen').onclick=()=>$('files').click()
  function playtest(report) {
    const panel=$('runtime'),test=report.info.playtest
    panel.replaceChildren()
    panel.hidden=!test
    if(!test) return
    const {scene}=report.info
    function remember(field,input,select){
      const key=report.sha+'|\0'+field
      const prior=drafts.get(key)
      if(prior){
        input.value=prior.text
        select.selectedIndex=prior.index
        select.disabled=true
      }
      input.oninput=()=>{
        select.disabled=!!input.value.trim()
        if(select.disabled)drafts.set(key,{text:input.value,index:select.selectedIndex})
        else drafts.delete(key)
      }
    }
    const details=make('details')
    const timing=v=>v==null?'unavailable':v.toFixed(2)+' ms'
    const size=value=>value.join(' × ')
    panel.append(make('h2','Playtest · '+test.status),
      make('p',(test.headless?'Headless':'Windowed')+' · '+test.frames+' observed frames · '+test.errorCount+' errors · '+test.warningCount+' warnings'),
      make('p','Mean '+timing(test.meanFrameMs)+' · Worst '+timing(test.worstFrameMs)),
      make('p','Requested '+size(test.requestedSize)+' · Window '+size(test.windowSize)+' · Viewport '+size(test.viewportSize)))
    if(test.p50FrameMs!=null) panel.append(make('p','Frame times · P50 '+timing(test.p50FrameMs)+' · P95 '+timing(test.p95FrameMs)+' · P99 '+timing(test.p99FrameMs)))
    if(report.trace.length){
      const trace=report.trace
      const peak=trace.findIndex(row=>row.durationMs===test.worstFrameMs)
      const profile=make('details'),frames=make('select'),message=make('input'),bar=make('div')
      const add=make('button','Add frame note')
      profile.append(make('summary','Frame timings · Slowest engine frame '+trace[peak].frame+' · '+timing(test.worstFrameMs)),
        make('p',trace.filter(row=>row.durationMs>16.67).length+' intervals over 16.67 ms · '+
          trace.filter(row=>row.durationMs>33.33).length+' over 33.33 ms. Includes waits and capture work.'))
      frames.setAttribute('aria-label','Measured engine frame')
      for(const [i,row] of trace.entries())
        option(frames,'Frame '+row.frame+' · '+timing(row.durationMs)+' at '+timing(row.elapsedMs),i)
      frames.selectedIndex=peak
      message.maxLength=1200
      message.placeholder='Frame timing feedback'
      message.setAttribute('aria-label',message.placeholder)
      remember('interval',message,frames)
      add.onclick=()=>{
        const row=trace[frames.selectedIndex],text=message.value.trim()
        if(!text){message.focus();return}
        try{
          annotate({name:report.name,scene,sha256:report.sha,sceneSha256:test.sceneSha256,
            reportSha256:report.sha,frame:row.frame,time:row.elapsedMs/1000,target:'Frame interval · '+timing(row.durationMs),text})
          message.value=''
          message.oninput()
          notice('Added the measured engine frame to Feedback.')
        }catch(e){notice(e.message,true)}
      }
      bar.className='bar'
      bar.append(frames,message,add)
      profile.append(bar)
      panel.append(profile)
    }
    if(test.layouts?.length){
      const layouts=make('details'),row=make('div')
      layouts.append(make('summary','Recorded UI layouts · '+test.layouts.length))
      row.className='recordedLayouts'
      for(const [index,layout] of test.layouts.entries()){
        const card=make('div'),controls=make('select'),text=make('input'),add=make('button','Add layout note')
        const label=size(layout.windowSize),items=[layout.required,...layout.issues].filter(Boolean)
          .filter((item,i,list)=>list.findIndex(c=>c.path===item.path)===i)
        card.append(make('strong',label+' · Frame '+layout.frame),
          make('p','Viewport '+size(layout.viewportSize)+' · '+layout.controls+' controls · '+layout.issues.length+' listed issues'))
        if(layout.error)card.append(make('p','Layout inspection failed.'))
        controls.setAttribute('aria-label','Recorded control at '+label)
        for(const item of items)option(controls,item.path+' · '+item.state,controls.length)
        const bounds=make('p')
        controls.onchange=()=>{
          const selected=items[controls.selectedIndex]
          bounds.textContent=selected?.bounds?'Bounds in pixels · '+selected.bounds.join(', '):'No bounds recorded.'
        }
        if(items.length)card.append(controls,bounds)
        text.placeholder='Layout feedback'
        text.maxLength=1200
        text.setAttribute('aria-label','Layout feedback at '+label)
        remember('layout'+index,text,controls)
        controls.onchange()
        add.onclick=()=>{
          const message=text.value.trim()
          if(!message){text.focus();return}
          const selected=items[controls.selectedIndex]
          const target=label+(selected?' · '+selected.path+' · '+selected.state:'')
          try{
            annotate({name:report.name,scene,sha256:report.sha,sceneSha256:test.sceneSha256,
              reportSha256:report.sha,frame:layout.frame,target,text:message})
            text.value=''
            text.oninput()
            notice('Added the measured layout to Feedback.')
          }catch(e){notice(e.message,true)}
        }
        card.append(text,add)
        row.append(card)
      }
      layouts.append(row)
      panel.append(layouts)
    }
    details.append(make('summary','Checks and runtime samples · '+test.checks.length+' checks'))
    details.open=test.status!=='passed'
    for(const c of test.checks){
      const line=make('p',(c.ok?'Passed':'Failed')+' · '+c.name+' · '+c.detail)
      if(!c.ok) line.className='error'
      details.append(line)
    }
    for (const e of test.errors) details.append(make('p',e.script+' · Line '+e.line))
    if(test.samples.length){
      const frames=make('select'), message=make('input'), save=make('button','Add playtest note')
      frames.setAttribute('aria-label','Runtime sample')
      for(const [index,v] of test.samples.entries()){
        const metrics=['Frame '+v.frame,timing(v.elapsedMs),v.nodeCount+' nodes',v.objects+' objects']
        if(Number.isFinite(v.processMs))metrics.push('Process '+timing(v.processMs))
        if(Number.isFinite(v.physicsMs))metrics.push('Physics '+timing(v.physicsMs))
        if(Number.isFinite(v.staticMemoryBytes))metrics.push((v.staticMemoryBytes/1048576).toFixed(1)+' MiB')
        if(Number.isFinite(v.drawCalls))metrics.push(v.drawCalls+' draw calls')
        if(Number.isFinite(v.primitives))metrics.push(v.primitives+' primitives')
        option(frames,metrics.join(' · '),index)
      }
      message.maxLength=2000
      message.placeholder='Playtest feedback'
      remember('sample',message,frames)
      message.setAttribute('aria-label',message.placeholder)
      save.onclick=()=>{
        const sample=test.samples[frames.selectedIndex],text=message.value.trim()
        if(!text){message.focus();return}
        try{
          annotate({name:report.name,scene,sha256:report.sha,sceneSha256:test.sceneSha256,
            frame:sample.frame,time:sample.elapsedMs/1000,text})
          message.value=''
          message.oninput()
          notice('Added the recorded sample to Feedback.')
        }catch(e){notice(e.message,true)}
      }
      const bar=make('div')
      bar.className='bar'
      bar.append(frames,message,save)
      details.append(bar)
    }
    panel.append(details)
    if(test.videoRequested&&!test.video) panel.append(make('p','Requested video is unavailable.'))
    for(const shot of [...test.screenshots,...(test.video?[test.video]:[])]) {
      const video=shot===test.video
      const title=video?'Match '+(shot.complete?'':'partial ')+'WebM · '+shot.frames.length+' samples':'Match PNG · Frame '+shot.frame
      const label=make('label',title+' · '+shot.width+' × '+shot.height+' · '+shot.path)
      const choose=make('input')
      choose.type='file'
      choose.accept=shot.mime
      choose.onchange=async()=>{
        const file=choose.files[0]
        choose.value=''
        if(!file)return
        try{
          if(file.size!==shot.bytes||file.size>32*1024*1024)throw Error()
          const digest=await crypto.subtle.digest('SHA-256',await file.arrayBuffer())
          if(Array.from(new Uint8Array(digest),b=>b.toString(16).padStart(2,'0')).join('')!==shot.sha256)throw Error()
          if(report!==active||$('scenePanel').hidden)return
          show('media')
          const source={scene,sceneSha256:test.sceneSha256,reportSha256:report.sha}
          await media.open([file],video?mark=>{
            const sample=shot.frames.findLast(f=>f.elapsedMs<=mark.time*1000+1e-7)
            return {...source,frame:sample?.frame}
          }:{...source,frame:shot.frame})
        }catch{notice('The selected file does not match this recording.',true)}
      }
      label.append(choose)
      panel.append(label)
    }
  }
  async function renderLog(file) {
    if(file.size>2*1024*1024) throw Error()
    const bytes=await file.arrayBuffer()
    const data=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes))
    if(data?.format!=='agent-renders/1') return false
    const {jobs}=data
    const label=v=>typeof v==='string'&&v.length>0&&v.length<=256
    const duration=v=>Number.isFinite(v)&&v>=0
    if(!Array.isArray(jobs)||jobs.length>16||jobs.some(j=>
      !label(j.scene)||!label(j.engine)||!label(j.started)||!Number.isFinite(Date.parse(j.started))||
      !['running','interrupted','complete','cancelled'].includes(j.status)||
      !duration(j.elapsed)||!Number.isSafeInteger(j.count)||j.count<0||
      !Array.isArray(j.frames)||j.frames.length!==Math.min(j.count,512)||
      j.frames.some(f=>!Number.isSafeInteger(f.frame)||!duration(f.seconds)))) throw Error()
    const hash=await crypto.subtle.digest('SHA-256',bytes)
    const sha256=Array.from(new Uint8Array(hash),v=>v.toString(16).padStart(2,'0')).join('')
    const list=$('jobs')
    list.replaceChildren()
    for(const [index,job] of jobs.entries()){
      const group=make('details')
      group.open=index===0
      group.append(make('summary',job.scene+' · '+job.status+' · '+job.count+' finished frames · '+job.elapsed.toFixed(3)+' s'))
      group.append(make('p',job.engine+' · '+new Date(job.started).toLocaleString()+' · Recorded at export'))
      if(job.frames.length){
        const frames=make('select'), note=make('input'), save=make('button','Add frame note')
        frames.setAttribute('aria-label','Recorded frame and duration')
        for(const [i,f] of job.frames.entries()) option(frames,'Frame '+f.frame+' · '+f.seconds.toFixed(4)+' s',i)
        note.placeholder='Frame feedback'
        note.setAttribute('aria-label',note.placeholder)
        note.maxLength=2000
        if(job.count>job.frames.length) group.append(make('p','Showing the last 512 frame timings.'))
        save.onclick=()=>{
          const text=note.value.trim()
          if(!text){note.focus();return}
          const sample=job.frames[frames.selectedIndex]
          try{
            annotate({name:file.name,sha256,scene:job.scene,started:job.started,frame:sample.frame,seconds:sample.seconds,text})
            note.value=''
            notice('Frame note added to Feedback.')
          }catch(e){notice(e.message,true)}
        }
        const bar=make('div')
        bar.className='bar'
        bar.append(frames,note,save)
        group.append(bar)
      }
      list.append(group)
    }
    $('renderName').textContent='Render history · '+file.name+' · '+jobs.length+' jobs'
    $('renders').hidden=false
    $('renders').open=true
    notice('Opened a local render snapshot. Timings are recorded values.')
    return true
  }
  $('closeRenders').onclick=()=>{$('jobs').replaceChildren();$('renders').hidden=true}
  $('files').onchange=async()=>{
    const files=Array.from($('files').files)
    $('files').value=''
    const models=files.filter(f=>/\.(obj|glb)$/i.test(f.name))
    if(models.length>2){notice('Choose up to two OBJ or GLB files.',true);return}
    const studies=files.filter(f=>/\.(tscn|gdshader)$/i.test(f.name)||(!$('interactivePanel').hidden&&/\.html?$/i.test(f.name)))
    const clips=files.filter(f=>!studies.includes(f)&&!models.includes(f)&&!f.name.toLowerCase().endsWith('.json'))
    let last, errors=[]
    for(const file of files.filter(f=>!studies.includes(f)&&!clips.includes(f)&&!models.includes(f))){
      try {
        if(await renderLog(file)) continue
        if(reports.size>=12){errors.push('Close a report to open more than 12.');continue}
        const r=await api.parse(file)
        if(!reports.has(r.sha)) reports.set(r.sha,r)
        last=r.sha
      } catch {errors.push(file.name+' is not a valid scene or timing report (maximum 2 MiB).')}
    }
    if(last) {
      show('scenes')
      display(last)
      notice(reports.size+' open · '+active.info.engine+' '+active.info.version)
    }
    if(clips.length){show('media');await media.open(clips)}
    if(studies.length){show('interactive');await interactive.open(studies)}
    if(models.length) {
      show('mesh')
      try {if(await openModel(models[0])&&models[1])await openReference(models[1])}
      catch(e){errors.push(e.message)}
    }
    if(errors.length) notice(errors.join(' '),true)
  }
  let view, asset, model, sequence=0
  let referenceView,reference,referenceRequest=0
  function camera(other,pose) {
    $('light').value=Math.round(pose.light*100)
    if(reference)other?.sync(pose)
  }
  let motionFrame=0, lastTick=0, clipIndex=0, motionTime=0, marked
  function pauseMotion(){
    if(motionFrame) cancelAnimationFrame(motionFrame)
    motionFrame=0
    $('playMotion').textContent='Play'
  }
  function clearMark(){
    marked=null
    $('markedPose').hidden=true
  }
  function seek(index,time){
    const clip=model.clips[index]
    const t=Math.max(0,Math.min(time,clip.duration))
    try {
      model.pose(index,t)
    } catch(e) {
      pauseMotion()
      $('clip').selectedIndex=clipIndex
      $('scrub').value=motionTime
      notice(e.message,true)
      return false
    }
    clipIndex=index
    motionTime=t
    if(reference&&$('linkTime').checked)seekReference(t)
    $('scrub').max=clip.duration
    $('scrub').value=t
    $('scrub').disabled=$('playMotion').disabled=!clip.duration
    const label=t.toFixed(3)+' / '+clip.duration.toFixed(3)+' s'
    $('timecode').textContent=label
    $('scrub').setAttribute('aria-valuetext',label)
    view.repaint()
    return true
  }
  function tick(now){
    if(document.hidden||$('meshPanel').hidden)return pauseMotion()
    const delta=now-lastTick
    if(delta>=1000/30){
      lastTick=now
      if(!seek(clipIndex,motionTime+delta*Number($('motionRate').value)/1000))return
      if(motionTime>=model.clips[clipIndex].duration)return pauseMotion()
    }
    motionFrame=requestAnimationFrame(tick)
  }
  $('playMotion').onclick=()=>{
    if(motionFrame)return pauseMotion()
    if(motionTime>=model.clips[clipIndex].duration&&!seek(clipIndex,0))return
    lastTick=performance.now()
    motionFrame=requestAnimationFrame(tick)
    $('playMotion').textContent='Pause'
  }
  $('clip').onchange=()=>{pauseMotion();seek($('clip').selectedIndex,0)}
  $('scrub').oninput=()=>{
    pauseMotion()
    const slider=$('scrub')
    seek(clipIndex,slider.valueAsNumber+.001>Number(slider.max)?Number(slider.max):slider.valueAsNumber)
  }
  document.addEventListener('visibilitychange',()=>{if(document.hidden)pauseMotion()})
  window.addEventListener('pagehide',pauseMotion)
  if(window.IntersectionObserver) new IntersectionObserver(([entry])=>{
    if(!entry.isIntersecting)pauseMotion()
  }).observe($('model'))
  function capturePose(){
    const other=reference&&$('noteFor').value==='reference'
    const chosen=other?reference.model:model
    const clip=chosen.clips?.[other?reference.index:clipIndex]
    const note={...(other?reference.asset:asset),view:view.pose()}
    if(clip){note.target=clip.label;note.time=other?reference.time:motionTime}
    if(chosen.materials?.length&&!$('materials').checked)note.target=[note.target,'Neutral shading'].filter(Boolean).join(' · ')
    return note
  }
  $('markPose').onclick=()=>{
    pauseMotion()
    marked=capturePose()
    $('poseInfo').textContent=['Marked view',marked.name,marked.sha256.slice(0,10),marked.target,
      marked.time!=null?marked.time.toFixed(3)+' s':null].filter(Boolean).join(' · ')
    $('markedPose').hidden=false
    $('meshNote').focus()
  }
  $('clearPose').onclick=clearMark
  $('meshNote').onfocus=pauseMotion
  $('meshChoose').onclick=()=>$('files').click()
  function caption(prefix,item,shape) {
    return prefix+' · '+item.name+' · '+item.sha256.slice(0,10)+' · '+shape.vertices+' vertices · '+shape.triangles+' triangles'
  }
  function describeMaterials(){
    const root=$('materialList')
    root.replaceChildren()
    function showMaterials(prefix,shape){
      if(!shape?.materials?.length)return
      if(shape.colors)root.append(make('p',prefix+' · Vertex colors multiply the base color.'))
      if(shape.materials.some(m=>m.blend))
        root.append(make('p',prefix+' · Transparent parts sort by estimated center depth. Intersecting surfaces and overlapping triangles can appear out of order.'))
      for(const m of shape.materials) {
        const image=shape.textures[m.slot]
        const summary=[prefix,m.name,m.doubleSided?'Double-sided':'Front faces',
          m.alpha==='MASK'?'Mask ≥ '+m.cutoff:m.blend?'Blended':'Opaque',
          'Linear RGBA '+m.tint.map(n=>Number(n.toFixed(3))).join(', ')]
        if(m.unlit)summary.push('Unlit')
        else {
          summary.push('Metallic '+m.metallic.toFixed(2),'Roughness '+m.roughness.toFixed(2))
          if(m.emission.some(v=>v>0))summary.push('Emission '+m.emission.map(n=>Number(n.toFixed(3))).join(', '))
        }
        if(image)summary.push(image.mime.slice(6).toUpperCase()+' '+image.width+' × '+image.height+' · UV '+m.uv)
        if(m.omitted.length)summary.push('Omitted '+m.omitted.join(', '))
        root.append(make('p',summary.join(' · ')))
      }
    }
    showMaterials('A',model)
    showMaterials('B',reference?.model)
    $('materialInfo').hidden=!root.children.length
    $('materials').disabled=$('materialInfo').hidden
    if(root.children.length)root.prepend(make('p','Lighting and transparency are approximate. Only base color textures are sampled. Bright emission clips at display white.'))
  }
  function seekReference(time) {
    const index=$('referenceClip').selectedIndex
    const clip=reference?.model.clips?.[index]
    if(!clip)return
    const t=Math.min(time,clip.duration)
    try{reference.model.pose(index,t)}
    catch(e){
      $('referenceClip').selectedIndex=reference.index
      $('linkTime').checked=false
      notice(e.message,true)
      return
    }
    reference.index=index
    reference.time=t
    $('referenceScrub').max=clip.duration
    $('referenceScrub').value=t
    $('referenceScrub').disabled=!clip.duration
    $('referenceTime').textContent=t.toFixed(3)+' / '+clip.duration.toFixed(3)+' s'
    referenceView.repaint()
  }
  function compareControls(){
    for(const id of ['primaryCaption','referencePanel','closeComparison','noteForLabel'])$(id).hidden=!reference
    $('noteFor').value='primary'
    $('referenceMotion').hidden=!reference?.model.clips?.length
    $('referenceClip').replaceChildren()
    if(reference){
      $('primaryCaption').textContent=caption('A',asset,model)
      $('referenceCaption').textContent=caption('B',reference.asset,reference.model)
      $('noteFor').options[0].textContent='A · '+asset.name
      $('noteFor').options[1].textContent='B · '+reference.asset.name
      $('linkTime').checked=!!model.clips?.length
      $('linkTimeLabel').hidden=!model.clips?.length
      reference.model.clips?.forEach((clip,i)=>option($('referenceClip'),clip.label,i))
      seekReference($('linkTime').checked?motionTime:0)
    }
    describeMaterials()
  }
  function discardReference(){
    referenceRequest++
    const previous=reference
    reference=null
    if(previous){
      referenceView.set(null)
      $('light').value=Math.round(view.pose().light*100)
    }
    compareControls()
  }
  $('closeComparison').onclick=()=>{
    if(!marked&&$('noteFor').value==='reference'&&$('meshNote').value.trim()) {
      notice('Save the comparison note or clear the draft first.')
      return
    }
    discardReference()
  }
  $('referenceClip').onchange=()=>seekReference($('linkTime').checked?motionTime:0)
  $('referenceScrub').oninput=()=>{
    pauseMotion()
    $('linkTime').checked=false
    seekReference($('referenceScrub').valueAsNumber)
  }
  $('linkTime').onchange=()=>{if($('linkTime').checked)seekReference(motionTime)}
  $('materials').onchange=()=>{
    view.materials($('materials').checked)
    referenceView?.materials($('materials').checked)
  }
  $('compareModel').onclick=()=>$('referenceFile').click()
  $('referenceFile').onchange=async()=>{
    const file=$('referenceFile').files[0]
    $('referenceFile').value=''
    if(!file)return
    try{await openReference(file)}catch(e){notice(e.message,true)}
  }
  let loadingModel=Promise.resolve()
  function prepareModel(file,valid,accept){
    // Both panes share one decode slot. Superseded selections never start.
    const task=loadingModel.then(()=>valid()&&loadModel(file,valid,accept))
    loadingModel=task.catch(()=>{})
    return task
  }
  async function loadModel(file,valid,accept){
    if(file.size>12*1024*1024) throw Error('Use an OBJ or GLB up to 12 MiB.')
    if(!/\.(obj|glb)$/i.test(file.name))throw Error('Choose an OBJ or GLB file.')
    const bytes=await file.arrayBuffer()
    if(!valid())return false
    const next=/\.glb$/i.test(file.name)?glbPreview.parse(bytes):meshPreview.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes))
    const hash=await crypto.subtle.digest('SHA-256',bytes)
    if(!valid())return false
    const images=await glbPreview.decodeTextures(next)
    try{
      if(!valid())return false
      const item={name:file.name,sha256:Array.from(new Uint8Array(hash),v=>v.toString(16).padStart(2,'0')).join('')}
      return accept(next,item,images)
    }finally{for(const image of images)image.close()}
  }
  async function openReference(file){
    const id=++referenceRequest
    return prepareModel(file,()=>id===referenceRequest,(next,item,images)=>{
      if(!marked&&$('noteFor').value==='reference'&&$('meshNote').value.trim())
        throw Error('Save the comparison note or clear the draft first.')
      referenceView??=meshPreview.viewport($('referenceModel'),p=>camera(view,p))
      const pose=view.pose()
      referenceView.set(next,images)
      reference={model:next,asset:item,index:0,time:0}
      view.sync(pose)
      referenceView.sync(pose)
      referenceView.materials($('materials').checked)
      $('light').value=Math.round(pose.light*100)
      compareControls()
      notice('Linked camera and lighting · Each version is fitted independently. Select A or B for feedback.')
      return true
    })
  }
  async function openModel(file){
    const request=++sequence
    return prepareModel(file,()=>request===sequence,(next,item,images)=>{
      if(($('meshNote').value.trim()||marked)&&!confirm('Discard the draft for the previous model?'))return false
      view??=meshPreview.viewport($('model'),p=>camera(referenceView,p))
      pauseMotion()
      view.set(next,images)
      model=next
      asset=item
      discardReference()
      displayModel()
      return true
    })
  }
  function displayModel(){
    clearMark()
    $('clip').replaceChildren()
    $('motion').hidden=!model.clips?.length
    if(model.clips?.length){
      model.clips.forEach((clip,i)=>option($('clip'),clip.label,i))
      seek(0,0)
    }
    $('meshName').textContent=asset.name
    $('meshNote').value=''
    $('meshInfo').textContent=model.vertices+' vertices · '+model.triangles+' triangles · '+
      (model.clips?.length?model.clips.length+' animation clip'+(model.clips.length===1?'':'s'):model.size.map(v=>Number(v.toPrecision(4))).join(' × ')+' file units')+
      (model.jointCount?' · Skinned · '+model.jointCount+' joint bindings':'')
    $('meshView').hidden=false
    $('light').value=-65
    notice(model.materials?.length?'Local material preview · '+model.textures.length+' embedded base color textures':
      'Geometry only · neutral lighting'+(model.unknown?' · Non-mesh data omitted':''))
  }
  $('resetView').onclick=()=>{view.reset();$('light').value=-65}
  $('minus').onclick=()=>view.move(0,0,1/1.2)
  $('plus').onclick=()=>view.move(0,0,1.2)
  $('edge').onchange=()=>view.edges($('edge').checked)
  $('light').oninput=()=>view.light(Number($('light').value)/100)
  $('saveMeshNote').onclick=()=>{
    const text=$('meshNote').value.trim()
    if(!text)return $('meshNote').focus()
    try{
      pauseMotion()
      annotate({...(marked||capturePose()),text})
      clearMark()
      $('meshNote').value=''
      notice('View and note added to feedback.')
    } catch(e){notice(e.message,true)}
  }
  function draftKey(){return active.sha+'|'+selected}
  $('comment').oninput=()=>{
    if($('comment').value) drafts.set(draftKey(),$('comment').value)
    else drafts.delete(draftKey())
  }
  $('note').onclick=()=>{
    const text=$('comment').value.trim()
    if(!text) return $('comment').focus()
    try {
      const {engine,scene,frame}=active.info
      annotate({engine,scene,frame,target:selected,sha256:active.sha,text})
      $('comment').value=''
      drafts.delete(draftKey())
      notice('Added a note for '+selected+'.')
    } catch(e){notice(e.message,true)}
  }
  function display(sha) {
    active=reports.get(sha)
    before=null
    $('intro').hidden=!!active
    $('desk').hidden=!active
    if(!active){window.sceneMap(null);return}
    $('report').replaceChildren()
    $('before').replaceChildren()
    option($('before'),'No comparison','')
    for(const r of reports.values()){
      const label=r.info.scene+' · '+r.sha.slice(0,8)
      option($('report'),label,r.sha)
      if(r!==active&&r.info.engine===active.info.engine) option($('before'),label,r.sha)
    }
    $('report').value=sha
    $('report').title=active.name+' · '+sha
    const info=active.info
    playtest(active)
    $('sceneName').textContent=info.scene
    $('stats').textContent=[info.engine+' '+info.version,active.nodes.size+' nodes',info.engine==='blender'?'Frame '+info.frame:null,
      ...Object.entries(info.totals||{}).filter(([k,v])=>k!=='nodes'&&Number.isFinite(v)).map(([k,v])=>v+' '+k)].filter(Boolean).join(' · ')
    const issues=info.validation?.issues
    $('validation').hidden=!Array.isArray(issues)
    $('issues').replaceChildren()
    if(Array.isArray(issues)) {
      $('validation').querySelector('summary').textContent='Reported issues · '+issues.length
      for (const x of issues.slice(0,100)) $('issues').append(make('p',typeof x==='string'?x:JSON.stringify(x)))
    }
    $('filter').value=''
    delta=new Map()
    select(active.nodes.keys().next().value)
    changes()
  }
  $('report').onchange=()=>display($('report').value)
  $('before').onchange=()=>{
    before=reports.get($('before').value)
    delta=api.compare(active,before)
    select(active.nodes.has(selected)?selected:active.nodes.keys().next().value)
    notice(before ? delta.size+' node differences by name or path.' : 'Comparison closed.')
  }
  $('closeReport').onclick=()=>{
    const keys=[...drafts.keys()].filter(k=>k.startsWith(active.sha+'|'))
    if((keys.length||(!active.saved&&active.edits.length))&&!confirm('Discard pending edits and draft comments for this report?')) return
    for(const key of keys) drafts.delete(key)
    reports.delete(active.sha)
    display(reports.keys().next().value)
    notice('Report closed.')
  }
  function list() {
    const filter=$('filter').value.trim().toLowerCase()
    const root=$('nodes'), items=document.createDocumentFragment()
    const offset=root.scrollTop
    for(const id of [...active.nodes.keys(),...[...delta.keys()].filter(id=>delta.get(id)==='Removed')]){
      const n=active.nodes.get(id)||before.nodes.get(id)
      const subtitle=[n.type,delta.get(id)].filter(Boolean).join(' · ')
      if(filter&&!(id+' '+n.name+' '+subtitle).toLowerCase().includes(filter)) continue
      const b=make('button')
      b.append(make('strong',n.name),make('small',subtitle))
      b.title=id
      b.setAttribute('aria-pressed',String(id===selected))
      b.onclick=()=>{select(id);root.querySelector('[aria-pressed=true]')?.focus({preventScroll:true})}
      items.append(b)
    }
    root.replaceChildren(items)
    root.scrollTop=offset
  }
  $('filter').oninput=list
  function describe(n,title){
    const panel=$('details')
    panel.append(make('strong',title))
    for(const k of ['type','parent','position','rotation','scale','material','vertices','faces',
      'projection','activeCamera','lens','orthoScale','shift','clip','useDOF','manualFocus','focusDistance','fStop',
      'energy','color','baseColor','metallic','roughness','lightColor','radius','scripts','resources']){
      const v=n[k]
      if(v==null||Array.isArray(v)&&!v.length) continue
      const format=x=>typeof x==='number'?Number(x.toFixed(5)):(typeof x==='string'?x:JSON.stringify(x))
      panel.append(make('p',k+' · '+(Array.isArray(v)?v.map(format).join(', '):format(v))))
    }
    const extra=make('details')
    extra.append(make('summary','Report fields'),make('p',JSON.stringify(n,null,2)))
    panel.append(extra)
  }
  function select(id){
    selected=id
    const n=active.nodes.get(id)
    $('editor').hidden=!id
    $('details').replaceChildren()
    if(n) describe(n,id)
    if(before?.nodes.has(id)&&delta.has(id)) describe(before.nodes.get(id),'Previous · '+id)
    $('proposal').hidden=!n?.ops.length
    $('comment').value=drafts.get(draftKey())||''
    $('note').disabled=!n
    $('comment').disabled=!n
    $('op').replaceChildren()
    if(n?.ops.length){
      for(const op of n.ops) option($('op'),api.rules[op][2],op)
      inputs()
    }
    list()
    window.sceneMap(active,id,target=>{
      $('filter').value=''
      select(target)
      $('nodes').querySelector('[aria-pressed=true]')?.scrollIntoView({block:'nearest'})
    })
  }
  function inputs(){
    const op=$('op').value
    const [lo,hi]=api.rules[op]
    const box=$('values')
    box.replaceChildren()
    if(op==='marker'){
      const label=make('label','Marker name'), input=make('input')
      input.type='text'
      input.maxLength=60
      label.append(input)
      box.append(label)
    }
    const existing=active.edits.find(e=>e.op===op&&e.target===selected&&op!=='marker')
    const values=existing?[].concat(existing.value):api.current(active,active.nodes.get(selected),op)
    if(op==='activeCamera'||op==='useDOF'){
      const label=make('label'), input=make('input')
      if(op==='activeCamera') box.append(make('p','Current camera · '+(active.info.camera||'None')))
      Object.assign(input,{type:'checkbox',checked:values[0]})
      label.append(input,op==='activeCamera'?' Use '+selected+' as the scene camera':' Enable depth of field')
      box.append(label)
      return
    }
    if(api.track(op)){
      const first=active.info.frame, end=Math.min(1048574,first+10000)
      const add=make('button','Add key'), remove=make('button','Remove last')
      const rows=make('div'), bar=make('div')
      bar.className='bar'
      bar.append(add,remove)
      box.append(make('p','Linear interpolation · 2–8 keys · last frame up to '+end),rows,bar)
      function buttons(){
        remove.disabled=rows.children.length<=2
        add.disabled=rows.children.length>=8
      }
      function appendKey(row){
        const group=make('fieldset')
        group.append(make('legend','Key '+(rows.children.length+1)))
        row.forEach((value,i)=>{
          const label=make('label',['Frame','X','Y','Z'][i]), input=make('input')
          Object.assign(input,{type:'number',min:i?lo:first,max:i?hi:end,step:i?'any':'1',
            value,readOnly:!i&&!rows.children.length,required:true})
          label.append(input)
          group.append(label)
        })
        rows.append(group)
        buttons()
      }
      values.forEach(appendKey)
      add.onclick=()=>{
        const [frame,...xyz]=Array.from(rows.lastElementChild.querySelectorAll('input'),i=>i.valueAsNumber)
        if(!Number.isInteger(frame)||frame>=end){notice('Choose a lower whole frame before adding a key.',true);return}
        appendKey([Math.min(end,frame+24),...xyz])
      }
      remove.onclick=()=>{rows.lastElementChild.remove();buttons()}
      return
    }
    values.forEach((v,i)=>{
      const label=make('label',op==='clip'?['Near','Far'][i]:values.length>1?(['color','baseColor','lightColor'].includes(op)?'RGBA':'XYZ')[i]:['marker','keyframe'].includes(op)?'Frame':'Value')
      const input=make('input')
      Object.assign(input,{type:'number',min:lo,max:hi,step:op==='marker'?'1':'any',required:true,readOnly:op==='keyframe'})
      if(Number.isFinite(v)) input.value=v
      label.append(input)
      box.append(label)
    })
  }
  $('op').onchange=inputs
  $('stage').onclick=()=>{
    const numbers=parent=>Array.from(parent.querySelectorAll('input[type=number]'),i=>i.valueAsNumber)
    const toggle=$('values').querySelector('input[type=checkbox]')
    const values=toggle?[toggle.checked]:api.track($('op').value)?Array.from($('values').querySelectorAll('fieldset'),numbers):numbers($('values'))
    try {
      api.stage(active,selected,$('op').value,values,$('values').querySelector('input[type=text]')?.value)
      changes()
      notice('Staged for '+active.info.scene+'. Save the proposal to review it in your editor.')
    } catch(e){notice(e.message,true)}
  }
  function changes(){
    $('changes').replaceChildren()
    $('download').disabled=!active.edits.length
    for(const e of active.edits){
      const value=e.op==='activeCamera'?(active.info.camera||'None')+' → '+e.target:
        e.op==='useDOF'?(e.value?'Enabled':'Disabled'):
        api.track(e.op)?e.value.map(([frame,...xyz])=>'Frame '+frame+' · '+xyz.join(', ')).join('\n'):[].concat(e.value).join(', ')
      row($('changes'),e.target,api.rules[e.op][2]+(api.track(e.op)?'\n':' · ')+value,()=>{
        active.edits.splice(active.edits.indexOf(e),1)
        active.saved=false
        changes()
        if(selected===e.target && e.op===$('op').value) inputs()
      })
    }
  }
  $('download').onclick=()=>{
    download(active.info.engine+'-edits.json',api.proposal(active))
    active.saved=true
  }
  window.addEventListener('beforeunload',e=>{
    if(interactive.dirty() || drafts.size || $('meshNote').value.trim() || notes.some(note=>unsaved.has(note)) || [...reports.values()].some(r=>r.edits.length&&!r.saved) ||
        [...$('mediaPanel').querySelectorAll('textarea')].some(t=>t.value.trim())){
      e.preventDefault()
      e.returnValue=true
    }
  })
  showNotes()
  if(views.includes(location.hash.slice(1)))show(location.hash.slice(1))
})()

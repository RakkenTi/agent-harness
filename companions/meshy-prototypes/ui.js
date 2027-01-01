'use strict'
;(() => {
  const desk=PrototypeDesk, $=id=>document.getElementById(id)
  const caps=['job','batch','reserve']
  let book=desk.empty(), quote=null, index=-1, viewport, dirty=false, picker='', generation=0
  const current=()=>book.jobs[index]
  function notice(message,error=false) {
    $('notice').textContent=message
    $('notice').classList.toggle('error',error)
  }
  const guard=fn=>async e=>{
    try {await fn(e)} catch(error) {notice(error.message,true)}
  }
  function save(name,value) {
    const link=document.createElement('a')
    link.href=URL.createObjectURL(new Blob([JSON.stringify(value)],{type:'application/json'}))
    link.download=name
    link.click()
    setTimeout(()=>URL.revokeObjectURL(link.href),30000)
  }
  function limits() {
    return desk.update(book,b=>{for(const key of caps)b.caps[key]=$(key).valueAsNumber})
  }
  function plan() {
    $('sheet').disabled=true
    if(current()){
      const a=current().args, cost=quote?.geometry[a.ai_model]
      $('properties').textContent=[a.ai_model,a.target_polycount+' '+a.topology+' faces',
        cost?cost+' credits at snapshot price':'Price unavailable'].join(' · ')
    }
    $('source').textContent=quote?'Snapshot · '+quote.balance+' credits · date and account unverified':
      'No price snapshot. Select a local get_balance JSON result.'
    try {
      const {items,total,issue}=desk.estimate(limits(),quote)
      $('total').textContent=items.length+' reviewed · '+total+' credits estimated '+issue
      $('sheet').disabled=!!issue
    } catch(e) {$('total').textContent=e.message}
  }
  function range() {
    const max=desk.models[$('model').value][$('topology').value]
    $('faces').max=max
    $('range').textContent='100 to '+max+' faces · untextured geometry only'
  }
  function modelChanged() {
    $('topology').replaceChildren(...Object.keys(desk.models[$('model').value]).map(v=>new Option(v,v)))
    range()
  }
  function feedbackChanged(){
    return current()?.asset && ($('note').value!==current().note || $('verdict').value!==current().verdict)
  }
  function switchSafe(){
    return !feedbackChanged() || confirm('Discard unrecorded feedback?')
  }
  function list() {
    $('count').textContent='Batch · '+book.jobs.length
    $('list').replaceChildren(...book.jobs.map((j,i)=>{
      const b=document.createElement('button')
      const state=j.task?.status || (j.reviewed?'Included':'Draft')
      b.textContent=(i+1)+' · '+state+' · '+j.args.prompt.slice(0,72)
      b.setAttribute('aria-pressed',String(i===index))
      b.onclick=guard(()=>{
        if(i===index || !switchSafe())return
        index=i
        draw()
        $('list').children[i].focus()
      })
      return b
    }))
    plan()
  }
  function draw() {
    generation++
    list()
    const j=current()
    $('empty').hidden=!!j
    $('details').hidden=!j
    $('preview').hidden=true
    viewport?.set(null)
    if (!j) return
    const a=j.args
    $('description').textContent=a.prompt
    $('request').textContent='Request '+a.request_id
    $('draft').hidden=!!j.task
    $('include').checked=j.reviewed
    const t=j.task
    $('task').hidden=!!t && ['FAILED','CANCELED','SUCCEEDED'].includes(t.status)
    $('state').textContent=t?'Imported · '+t.id+' · '+t.status+
      (t.progress===null?' · Progress unknown':' · '+t.progress+'%')+
      (['RESULT_UNKNOWN','CREATING'].includes(t.status)?' · Check the same task. Do not submit again.':''):
      'No task linked. Choose a local create receipt or a matching get_task JSON result.'
    $('glb').hidden=t?.status!=='SUCCEEDED'
    $('feedback').hidden=!j.asset
    $('stats').textContent=j.asset?j.asset.vertices+' vertices · '+j.asset.triangles+
      ' triangles · SHA-256 '+j.asset.sha256+' · Local selection, origin unverified':''
    $('verdict').value=j.verdict
    $('note').value=j.note
  }
  function change(next,message) {
    book=next
    dirty=true
    draw()
    notice(message)
  }
  $('model').onchange=modelChanged
  $('topology').onchange=range
  for(const key of caps)$(key).oninput=()=>{dirty=true;plan()}
  $('add').onclick=guard(()=>{
    if(!switchSafe())return
    const next=desk.add(book,$('prompt').value,$('model').value,$('topology').value,$('faces').valueAsNumber)
    index=next.jobs.length-1
    $('prompt').value=''
    change(next,'Draft added. Check the model, prompt and face target.')
  })
  $('include').onchange=guard(()=>{
    book=desk.update(book,b=>{b.jobs[index].reviewed=$('include').checked})
    dirty=true
    list()
  })
  $('copy').onclick=guard(()=>{
    if($('prompt').value && !confirm('Replace text in the editor?'))return
    const a=current().args
    $('prompt').value=a.prompt
    $('model').value=a.ai_model
    modelChanged()
    $('topology').value=a.topology
    range()
    $('faces').value=a.target_polycount
    $('prompt').focus()
    notice('Edit the brief to add a separate draft. The original stays in the batch.')
  })
  $('remove').onclick=guard(()=>{
    if(current().task || !confirm('Remove this local draft? This cannot cancel an external task.'))return
    const next=desk.update(book,b=>b.jobs.splice(index,1))
    index=Math.min(index,next.jobs.length-1)
    change(next,'Draft removed.')
  })
  $('record').onclick=guard(()=>{
    book=desk.update(book,b=>{
      const j=b.jobs[index]
      j.verdict=$('verdict').value
      j.note=$('note').value
    })
    generation++
    dirty=true
    notice('Feedback recorded. Save the batch to keep it.')
  })
  $('save').onclick=guard(()=>{
    if(feedbackChanged())throw Error('Record feedback before saving.')
    book=limits()
    save('meshy-batch.json',book)
    dirty=false
    notice('Batch download requested. Check the saved file. Unadded editor text stays here.')
  })
  $('sheet').onclick=guard(()=>{
    const result=desk.sheet(limits(),quote)
    save('meshy-proposal.json',result)
    notice('Local proposal download requested. No permission to spend is included.')
  })
  for(const id of ['open','prices','task','glb'])$(id).onclick=guard(()=>{
    if(id==='open' && (dirty || feedbackChanged()) && !confirm('Replace the current batch and recorded feedback?'))return
    if(id!=='open' && id!=='prices' && !switchSafe())return
    picker=id
    $('file').accept=id==='glb'?'.glb':'.json'
    $('file').value=''
    $('file').click()
  })
  $('file').onchange=guard(async()=>{
    const file=$('file').files[0], action=picker, at=++generation
    if(!file)return
    if(action==='prices') {quote=null;plan()}
    if(file.size>(action==='glb'?12*1024*1024:desk.maxFile))throw Error('Choose JSON up to 512 KiB or GLB up to 12 MiB.')
    const bytes=await file.arrayBuffer()
    if(at!==generation)return
    if(action==='glb'){
      const result=await desk.attach(book,index,bytes)
      if(at!==generation)return
      viewport??=meshPreview.viewport($('canvas'))
      change(result.book,'Local geometry loaded. Use arrows to rotate and + or − to zoom.')
      viewport.set(result.model)
      $('preview').hidden=false
      viewport.repaint()
      return
    }
    const raw=new TextDecoder('utf-8',{fatal:true}).decode(bytes)
    if(action==='open'){
      book=desk.restore(raw)
      index=book.jobs.length?0:-1
      quote=null
      for(const key of caps)$(key).value=book.caps[key]
      dirty=false
      draw()
      notice('Batch opened. Review drafts again and import a current local price snapshot.')
    } else if(action==='prices'){
      quote=desk.prices(raw)
      plan()
      notice('Prices loaded for this session. The snapshot cannot verify funds or authorize generation.')
    } else if(action==='task'){
      const next=desk.status(book,index,raw)
      const t=next.jobs[index].task
      if(!current().task && !confirm('Link task '+t.id+' to this draft? Verify the task ID. '+
        'A local file cannot prove ownership.'))return
      change(next,'Local task snapshot recorded. This task is excluded from new proposals.')
    }
  })
  $('edges').onchange=()=>viewport?.edges($('edges').checked)
  $('reset').onclick=()=>viewport?.reset()
  window.addEventListener('beforeunload',e=>{
    if(dirty || feedbackChanged() || $('prompt').value.trim()){e.preventDefault();e.returnValue=true}
  })
  modelChanged()
  draw()
})()

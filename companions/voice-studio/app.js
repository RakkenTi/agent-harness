'use strict'
const d=globalThis.VoiceDesk
const $=id=>document.getElementById(id)
if(parent!==window)window.addEventListener('message',event=>{
  if(event.source===parent && event.data==='creative-pause/1')$('audio').pause()
})
document.addEventListener('visibilitychange',()=>{if(document.hidden)$('audio').pause()})
const say=(text,warn=false)=>{
  $('notice').textContent=text
  $('notice').classList.toggle('warn',warn)
}
const node=(tag,text)=>{
  const item=document.createElement(tag)
  item.textContent=text
  return item
}
let book=d.blank(), selected=-1, revision=0, take=0, mode, dirty=false
let audioURL
const clips=new Map()
const cue=()=>book.cues[selected]
const version=()=>cue()?.versions[revision]
const current=()=>cue() && revision===cue().versions.length-1
const recording=()=>version()?.takes[take]
const voiceName=id=>book.voices.find(v=>v.id===id)?.name
const cueName=c=>c.role==='@sfx'?'Sound effect':c.role
const leaveNote=()=>!$('note').value || confirm('Discard the unsaved feedback?')
function download(file,name) {
  const link=node('a','')
  const url=URL.createObjectURL(file)
  link.download=name
  link.href=url
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(()=>URL.revokeObjectURL(url),30000)
}
function rates() {
  const value=id=>$(id).validity.valid ? ($(id).value===''?null:$(id).valueAsNumber) : NaN
  return {speech:value('speech'),effect:value('effect'),cap:value('cap')}
}
function quote(cues) {
  const q=d.estimate(cues,rates())
  const amount=q.credits===null?'Credits unknown':'Estimated '+q.credits+' credits'
  return [q.characters+' UTF-16 units · '+q.seconds+' s of SFX · '+amount+
    (q.over===true?' · Over planning cap':''),q.over===true]
}
function budget() {
  const pending=book.cues.filter(c=>['Queued','Adjust','Rejected'].includes(d.status(d.current(c))))
  let summary,warn
  try {
    ;[summary,warn]=quote(pending)
    $('estimate').textContent=cue()?'One attempt · '+quote([{role:cue().role,versions:[version()]}])[0]:''
  } catch(error) {
    summary=error.message
    warn=true
    $('estimate').textContent='Check the planning rates.'
  }
  $('total').textContent=pending.length+' pending · '+summary
  $('total').classList.toggle('warn',warn)
}
function voices() {
  const q=$('search').value.trim().toLowerCase()
  const items=book.voices.filter(v=>(v.name+' '+v.id).toLowerCase().includes(q))
  $('voice').replaceChildren(...items.map(v=>new Option(v.name+' · '+v.id,v.id)))
  $('assign').disabled=!items.length
}
function casting() {
  voices()
  $('cast').replaceChildren()
  for (const c of book.cast) {
    const button=node('button',c.role)
    button.append(node('small',voiceName(c.voice)))
    button.onclick=()=>{
      $('role').value=c.role
      $('search').value=''
      voices()
      $('voice').value=c.voice
      $('voice').focus()
    }
    $('cast').append(button)
  }
}
function queue() {
  const filter=$('filter').value
  const list=$('queue')
  list.replaceChildren()
  for (const [i,c] of book.cues.entries()) {
    const v=d.current(c), status=d.status(v)
    if (filter!=='All' && filter!==status) continue
    const button=node('button','')
    button.append(node('small',(i+1)+' · '+cueName(c)+' · '+status),node('span',v.text))
    if (selected===i) button.setAttribute('aria-current','true')
    button.onclick=()=>{if (leaveNote()) select(i)}
    list.append(button)
  }
  $('count').textContent=list.children.length+' of '+book.cues.length+' cues'
  $('empty').hidden=!!book.cues.length
}
function stop() {
  $('audio').pause()
  $('audio').removeAttribute('src')
  $('audio').load()
  if (audioURL) URL.revokeObjectURL(audioURL)
  audioURL=undefined
}
function playhead() {
  stop()
  $('note').value=''
  const t=recording()
  if (!t) return
  $('takes').value=String(take)
  const file=clips.get(t.hash)
  const linked=file && t.bytes===file.size && t.type===file.type
  $('linkStatus').textContent=linked?'Local audio · '+t.bytes+' bytes':'Choose the matching original file to listen. Its SHA-256 must match.'
  $('audio').hidden=!linked
  $('download').disabled=!linked
  $('relink').hidden=!!linked
  const v=version()
  const accepted=d.status(v)==='Accepted'
  $('decision').hidden=!current() || !linked || (accepted && v.reviews.at(-1).take!==take)
  $('accept').disabled=accepted
  if (linked) {
    audioURL=URL.createObjectURL(file)
    $('audio').src=audioURL
  }
}
function select(index,rev,which) {
  selected=index
  revision=rev ?? (cue()?.versions.length || 1)-1
  const v=version()
  queue()
  budget()
  $('pick').hidden=!!v
  $('review').hidden=!v
  if (!v) return stop()
  const c=cue()
  $('version').replaceChildren(...c.versions.map((r,i)=>new Option(
    'Cue '+(selected+1)+' · Revision '+(i+1)+' · '+d.status(r)+(i===c.versions.length-1?'':' · History'),String(i))))
  $('version').value=String(revision)
  $('speaker').textContent=v.voice?c.role+' · '+voiceName(v.voice)+' · '+v.voice:'Sound effect · '+v.seconds+' s target'
  $('words').textContent=v.text
  $('direction').textContent=v.direction
  $('revise').disabled=!current()
  $('attach').disabled=!current() || d.status(v)==='Accepted'
  $('exportCue').disabled=$('attach').disabled || v.takes.length>=24
  $('player').hidden=!v.takes.length
  $('takes').replaceChildren(...v.takes.map((item,i)=>new Option('Take '+(i+1)+' · '+item.hash.slice(0,10),String(i))))
  $('history').replaceChildren(...v.reviews.map(r=>node('li','Take '+(r.take+1)+' · '+r.decision+
    ' at '+(r.atMs/1000)+' s'+(r.note?' · '+r.note:''))))
  take=which ?? v.reviews.at(-1)?.take ?? v.takes.length-1
  playhead()
}
function commit(next,message) {
  book=next
  dirty=true
  say(message+' Save the session to keep changes.')
}
$('search').oninput=voices
$('filter').onchange=queue
for (const id of ['speech','effect','cap']) $(id).oninput=budget
$('voiceForm').onsubmit=e=>{
  e.preventDefault()
  try {
    const id=$('identifier').value.trim()
    commit(d.voices(book,JSON.stringify({voices:[{voice_id:id,name:$('name').value.trim()}]})),'Voice added.')
    $('search').value=''
    voices()
    $('voice').value=id
    $('voiceForm').reset()
    $('voiceForm').parentElement.open=false
  } catch(error) { say(error.message,true) }
}
$('castForm').onsubmit=e=>{
  e.preventDefault()
  try {
    const role=$('role').value.trim()
    commit(d.cast(book,role,$('voice').value),'Casting saved. Existing revisions retain their original voice.')
    $('role').value=''
    casting()
  } catch(error) { say(error.message,true) }
}
function preview() {
  const role=$('character').value
  $('duration').hidden=$('seconds').disabled=role!=='@sfx'
  const v={text:$('text').value,seconds:$('seconds').valueAsNumber}
  const casting=role==='@sfx'?'Effect':voiceName(book.cast.find(c=>c.role===role).voice)
  try {
    $('quote').textContent=$('seconds').validity.valid ?
      casting+' · '+quote([{role,versions:[v]}])[0] : 'Check the target duration.'
  } catch(error) { $('quote').textContent=error.message }
}
function edit(revise) {
  $('character').replaceChildren(...book.cast.map(c=>new Option(c.role,c.role)),new Option('Sound effect','@sfx'))
  $('character').disabled=revise
  const v=revise?version():null
  if (v) $('character').value=cue().role
  $('editorTitle').textContent=revise?'Revise cue '+(selected+1):'New cue'
  $('submit').textContent=revise?'Queue revision':'Queue cue'
  $('text').value=v?.text || ''
  $('instructions').value=v?.direction || ''
  $('seconds').value=v?.seconds ?? 2
  $('error').textContent=''
  preview()
  $('editor').showModal()
}
$('cueForm').oninput=preview
$('add').onclick=()=>edit(false)
$('revise').onclick=()=>edit(true)
$('cancel').onclick=()=>$('editor').close()
$('cueForm').onsubmit=e=>{
  e.preventDefault()
  const revise=$('character').disabled
  try {
    const next=d.queue(book,$('character').value,$('text').value,$('instructions').value,
      $('seconds').valueAsNumber,revise?selected:-1)
    if (!leaveNote()) return
    commit(next,'Queued locally. No audio generated.')
    $('editor').close()
    $('filter').value='All'
    select(revise?selected:book.cues.length-1)
  } catch(error) { $('error').textContent=error.message }
}
$('version').onchange=()=>{
  if (leaveNote()) select(selected,Number($('version').value))
  else $('version').value=String(revision)
}
$('takes').onchange=()=>{
  if (leaveNote()) {take=Number($('takes').value);playhead()}
  else $('takes').value=String(take)
}
for (const action of ['accept','adjust','reject']) $(action).onclick=()=>{
  try {
    const audio=$('audio')
    if (!audioURL || !current() || audio.error || !Number.isFinite(audio.duration)) throw Error('Load a playable take before reviewing it.')
    const vote=$(action).textContent
    commit(d.review(book,selected,take,vote,$('note').value,Math.round(audio.currentTime*1000)),'Review recorded.')
    $('filter').value='All'
    select(selected,revision,take)
  } catch(error) { say(error.message,true) }
}
$('download').onclick=()=>download(clips.get(recording().hash),'cue-'+(selected+1)+'-r'+(revision+1)+'-take-'+
  (take+1)+(recording().type==='audio/wav'?'.wav':'.mp3'))
$('exportCue').onclick=()=>{
  if(!current() || $('exportCue').disabled)return
  const {text,voice,seconds}=version()
  if(!voice && (seconds<0.5 || seconds>30 || text.length>450))
    return say('For the companion, revise the effect to 0.5–30 seconds and at most 450 UTF-16 units.',true)
  const payload={format:'voice-cue/1',id:crypto.randomUUID().replaceAll('-',''),text,voice,seconds}
  download(new Blob([JSON.stringify(payload)],{type:'application/json'}),'cue-'+(selected+1)+'-r'+(revision+1)+'.json')
  say('Local cue download requested. Review it in the terminal. Nothing was sent or charged.')
}
$('save').onclick=()=>{
  if ($('note').value) return say('Record or clear the pending feedback before saving.',true)
  download(new Blob([JSON.stringify(book)],{type:'application/json'}),'voice-session.json')
  dirty=false
  say('Private session download requested. Keep the audio files separately.')
}
for (const action of ['open','catalogue','script','account','attach','relink']) $(action).onclick=()=>{
  mode=action
  $('file').accept=['attach','relink'].includes(action)?'.mp3,.wav':action==='script'?'.tsv':'.json'
  $('file').click()
}
async function clip(file,meta) {
  const blob=file.slice(0,file.size,meta.type)
  const player=new Audio()
  const url=URL.createObjectURL(blob)
  try {
    await new Promise((resolve,reject)=>{
      const fail=()=>reject(Error('Choose decodable audio with a known duration.'))
      const timer=setTimeout(fail,8000)
      player.onloadedmetadata=()=>{
        clearTimeout(timer)
        if (Number.isFinite(player.duration) && player.duration>0) resolve()
        else fail()
      }
      player.onerror=()=>{clearTimeout(timer);fail()}
      player.preload='metadata'
      player.src=url
    })
    return blob
  } finally { URL.revokeObjectURL(url) }
}
$('file').onchange=async()=>{
  const file=$('file').files[0]
  if (!file) return
  $('file').value=''
  const action=mode, prior=book, target=version(), before=recording()
  const same=()=>{
    if (book!==prior || target!==version() || before!==recording() || $('editor').open)
      throw Error('The selection changed. Choose the file again.')
  }
  try {
    if (action==='attach' || action==='relink') {
      const meta=await d.audio(file)
      same()
      if (action==='relink' && (meta.hash!==before?.hash || meta.type!==before.type || meta.bytes!==before.bytes))
        throw Error('This file does not match the saved take.')
      const data=await clip(file,meta)
      same()
      if (action==='attach') {
        const next=d.attach(book,selected,meta)
        if (!leaveNote()) return
        commit(next,'Take attached.')
      } else say('Original audio matched and relinked for this session.')
      clips.set(meta.hash,data)
      select(selected,revision,action==='attach'?version().takes.length-1:take)
      return
    }
    if (file.size>d.limit) throw Error('Choose a UTF-8 file up to 4 MiB.')
    const raw=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer())
    same()
    if (action==='account') {
      const {used,limit,remaining}=d.subscription(raw)
      $('balance').textContent='Unverified file · '+used+' of '+limit+' characters used · '+remaining+
        ' remaining at capture. Live credit balance unknown.'
      say('Read character counts only. This snapshot cannot authorize use.')
    } else if (action==='catalogue') {
      commit(d.voices(book,raw),'Voice list imported.')
      $('search').value=''
      casting()
    } else if (action==='script') {
      const first=book.cues.length, next=d.script(book,raw)
      if (!leaveNote()) return
      commit(next,'Script imported.')
      $('filter').value='All'
      select(first)
    } else {
      const restored=d.restore(raw)
      if (!confirm('Open a trusted session with its local decisions? This replaces all unsaved work and unlinks audio.')) return
      book=restored
      dirty=false
      clips.clear()
      $('note').value=$('search').value=$('role').value=''
      $('voiceForm').reset()
      $('balance').textContent='Live credit balance unknown. No account connected.'
      for (const id of ['speech','effect','cap']) $(id).value=''
      $('filter').value='All'
      casting()
      select(book.cues.length?0:-1)
      say('Session restored. Relink original audio before playback.')
    }
  } catch(error) { say(error.message,true) }
}
window.addEventListener('beforeunload',e=>{
  if (dirty || $('note').value || $('editor').open) {e.preventDefault();e.returnValue=true}
})
casting()
select(-1)

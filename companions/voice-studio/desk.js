'use strict'
globalThis.VoiceDesk = (() => {
  const limit = 4*1024*1024
  const clipLimit = 32*1024*1024
  const format = 'voice-studio/1'
  const blank = () => ({format,voices:[],cast:[],cues:[]})
  const check = (pass, message='Check the file format and field limits.') => { if (!pass) throw Error(message) }
  function exact(value,fields) {
    const names = fields.split(' ')
    check(value && typeof value==='object' && !Array.isArray(value) &&
      Object.keys(value).length===names.length && names.every(k=>Object.hasOwn(value,k)))
  }
  function list(values,max,min=0) {
    check(Array.isArray(values) && values.length>=min && values.length<=max,'Collection size outside the supported limits.')
    return values
  }
  function label(s,max,optional=false) {
    check(typeof s==='string' && s.length<=max && (optional || s.trim()) &&
      !/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\u202a-\u202e\u2066-\u2069]/.test(s) &&
      !/(?:\bsk[-_][a-zA-Z0-9_-]{16,}|xi-api-key\s*[:=]|authorization\s*:\s*bearer)/i.test(s),
      'Check text length and remove any credentials or control characters.')
    return s
  }
  const integer = (n,max=1e9) => Number.isSafeInteger(n) && n>=0 && n<=max
  function parse(raw) {
    check(typeof raw==='string' && new TextEncoder().encode(raw).length<=limit,'Choose a UTF-8 file up to 4 MiB.')
    let data
    try { data=JSON.parse(raw) } catch { throw Error('Choose valid JSON.') }
    const levels=[]
    for (const [item] of raw.matchAll(/"(?:\\.|[^"\\])*"(?:\s*:)?|[{}[\]]/gu)) {
      if (item==='{' || item==='[') levels.push(new Set())
      else if (item==='}' || item===']') levels.pop()
      else if (item.endsWith(':')) {
        const key=JSON.parse(item.slice(0,-1))
        check(!levels.at(-1).has(key),'Duplicate fields are not allowed.')
        levels.at(-1).add(key)
      }
      check(levels.length<=24,'File nested too deeply.')
    }
    return data
  }
  function validate(book) {
    exact(book,'format voices cast cues')
    check(book.format===format)
    const voices = new Set(), cast = new Set()
    for (const v of list(book.voices,500)) {
      exact(v,'id name')
      check(/^[A-Za-z0-9_-]+$/.test(label(v.id,96)) && !voices.has(v.id),'Use a unique voice ID with letters, numbers, underscores or hyphens.')
      label(v.name,150)
      voices.add(v.id)
    }
    for (const c of list(book.cast,200)) {
      exact(c,'role voice')
      check(label(c.role,80)===c.role.trim() && !/[\r\n\t]/.test(c.role) && !cast.has(c.role) &&
        c.role!=='@sfx' && voices.has(c.voice),'Each character needs one known voice. The name @sfx is reserved.')
      cast.add(c.role)
    }
    for (const c of list(book.cues,500)) {
      exact(c,'role versions')
      check(c.role==='@sfx' || cast.has(c.role),'Assign a voice to each character first.')
      for (const v of list(c.versions,50,1)) {
        exact(v,'text direction voice seconds takes reviews')
        label(v.text,4000)
        label(v.direction,1000,true)
        check(c.role==='@sfx' ? v.voice===null && Number.isFinite(v.seconds) && v.seconds>=0.1 &&
          v.seconds<=60 && Number.isInteger(v.seconds*10) : voices.has(v.voice) && v.seconds===null,
          'Effects need a target duration from 0.1 to 60 seconds in tenths. Dialogue needs a voice.')
        const hashes = new Set()
        for (const t of list(v.takes,24)) {
          exact(t,'hash bytes type')
          check(/^[a-f0-9]{64}$/.test(label(t.hash,64)) && integer(t.bytes,clipLimit) && t.bytes>=32 &&
            ['audio/mpeg','audio/wav'].includes(t.type) && !hashes.has(t.hash),'Choose a distinct local MP3 or WAV take.')
          hashes.add(t.hash)
        }
        for (const r of list(v.reviews,100)) {
          exact(r,'take decision note atMs')
          check(integer(r.take,v.takes.length-1) && ['Accept','Adjust','Reject'].includes(r.decision) && integer(r.atMs))
          label(r.note,1000,r.decision==='Accept')
        }
      }
    }
    check(new TextEncoder().encode(JSON.stringify(book)).length<=limit,'The archive would exceed 4 MiB.')
    return book
  }
  const restore = raw=>validate(parse(raw))
  function update(book,edit) {
    const copy = structuredClone(book)
    edit(copy)
    return validate(copy)
  }
  // Only keep fields necessary to assign a voice. Never load preview URLs.
  function voices(book,raw) {
    const data = parse(raw)
    return update(book,b=>{
      for (const voice of list(data?.voices,500,1)) {
        check(voice && typeof voice==='object')
        const {voice_id:id,name} = voice
        const existing = b.voices.find(v=>v.id===id)
        if (!existing) b.voices.push({id,name})
        else check(existing.name===name,'Voice ID already has another name. Check the catalogue.')
      }
    })
  }
  function cast(book,role,voice) {
    return update(book,b=>{
      const actor = b.cast.find(c=>c.role===role)
      if (actor) actor.voice=voice
      else b.cast.push({role,voice})
    })
  }
  const current = cue=>cue.versions.at(-1)
  function version(b,role,text,direction,seconds) {
    const effect = role==='@sfx'
    return {text,direction,voice:effect?null:b.cast.find(c=>c.role===role)?.voice,
      seconds:effect?seconds:null,takes:[],reviews:[]}
  }
  function queue(book,role,text,direction='',seconds=null,index=-1) {
    return update(book,b=>{
      const next = version(b,role,text,direction,seconds)
      if (index===-1) b.cues.push({role,versions:[next]})
      else {
        const cue=b.cues[index]
        check(cue?.role===role,'Choose the same role when revising a cue.')
        check(['voice','text','direction','seconds'].some(k=>current(cue)[k]!==next[k]),
          'Change the script, direction, duration or casting before creating a revision.')
        cue.versions.push(next)
      }
    })
  }
  function script(book,raw) {
    check(typeof raw==='string' && raw.length<=limit)
    const lines=raw.replace(/^\uFEFF/,'').replace(/\r\n/g,'\n').replace(/\n$/,'').split('\n',501)
    return update(book,b=>{
      for (const [i,line] of list(lines,500,1).entries()) {
        const cells=line.split('\t',4)
        const role=cells[0], effect=role==='@sfx'
        check((effect ? cells.length===3 && /^\d{1,2}(\.\d)?$/.test(cells[1]) :
          cells.length===2 && b.cast.some(c=>c.role===role)) && cells.at(-1).trim(),
          'Line '+(i+1)+' needs an assigned character and text, or @sfx, seconds and prompt. Separate fields with tabs.')
        b.cues.push({role,versions:[version(b,role,cells.at(-1),'',effect?Number(cells[1]):null)]})
      }
    })
  }
  function status(v) {
    const last=v.reviews.at(-1)
    if (last?.decision==='Accept') return 'Accepted'
    if (!v.takes.length) return 'Queued'
    if (!last || last.take!==v.takes.length-1) return 'Review'
    return last.decision==='Adjust' ? 'Adjust' : 'Rejected'
  }
  function attach(book,index,take) {
    return update(book,b=>{
      const v=current(b.cues[index])
      check(status(v)!=='Accepted','Save a revision or reopen the accepted take before adding another.')
      v.takes.push({...take})
    })
  }
  function review(book,index,take,decision,note,atMs) {
    return update(book,b=>{
      const v=current(b.cues[index])
      check(decision==='Accept' || note.trim(),'Add feedback for an adjustment or rejection.')
      check(status(v)!=='Accepted' || (v.reviews.at(-1).take===take && decision!=='Accept'),
        'Reopen the accepted take with an adjustment or rejection first.')
      v.reviews.push({take,decision,note,atMs})
    })
  }
  // Rates are user assumptions, never authenticated quotes or spending controls.
  function estimate(cues,rates) {
    const {speech,effect,cap}=rates
    check([speech,effect,cap].every(n=>n===null || integer(n,1000000)) &&
      speech!==0 && effect!==0,'Use whole positive rates or leave unknown rates blank.')
    let characters=0,tenths=0
    for (const cue of cues) {
      const v=current(cue)
      if (cue.role==='@sfx') tenths+=Math.round(v.seconds*10)
      // Match the native companion's conservative UTF-16 count.
      else characters+=v.text.length
    }
    const unknown=(characters && speech===null) || (tenths && effect===null)
    const milli=unknown?null:characters*speech+100*tenths*effect
    return {characters,seconds:tenths/10,credits:milli===null?null:milli/1000,
      over:cap===null || milli===null ? null : milli>cap*1000}
  }
  function subscription(raw) {
    const data=parse(raw)
    const used=data?.character_count, limit=data?.character_limit
    check(integer(used,Number.MAX_SAFE_INTEGER) && integer(limit,Number.MAX_SAFE_INTEGER),
      'Choose a subscription snapshot with numeric character count and limit.')
    return {used,limit,remaining:Math.max(0,limit-used)}
  }
  async function audio(file) {
    check(file && file.size>=32 && file.size<=clipLimit,'Choose an MP3 or WAV file up to 32 MiB.')
    const data=await file.arrayBuffer(), bytes=new Uint8Array(data)
    const match=(s,i=0)=>[...s].every((c,n)=>bytes[i+n]===c.charCodeAt(0))
    const wav=/\.wav$/i.test(file.name) && match('RIFF') && match('WAVE',8)
    const mp3=/\.mp3$/i.test(file.name) && (match('ID3') || (bytes[0]===255 && (bytes[1]&224)===224))
    check(wav || mp3,'The audio header and extension must match.')
    const hash=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',data)),
      n=>n.toString(16).padStart(2,'0')).join('')
    return {hash,bytes:bytes.length,type:wav?'audio/wav':'audio/mpeg'}
  }
  return Object.freeze({blank,restore,voices,cast,queue,script,current,status,attach,review,
    estimate,subscription,audio,limit,clipLimit})
})()

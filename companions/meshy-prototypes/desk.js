'use strict'
globalThis.PrototypeDesk = (() => {
  const format = 'meshy-prototypes/1'
  const maxFile = 512 * 1024
  const models = {'meshy-t3-preview':{quad:15000,triangle:30000},'meshy-t3':{quad:25000,triangle:50000},
    'meshy-t2.5':{triangle:30000},'meshy-t2':{triangle:15000}}
  const receipts = ['RESULT_UNKNOWN','CREATING','CREATED']
  const terminal = ['SUCCEEDED','FAILED','CANCELED']
  const phases = [...receipts,'PENDING','IN_PROGRESS',...terminal]
  const check = (ok, reason='Check the file format, fields and limits.') => {
    if (!ok) throw Error(reason)
  }
  const whole = (n,min=0,max=1000000) => Number.isSafeInteger(n) && n>=min && n<=max
  function exact(o,names) {
    const keys = names.split(' ')
    check(o && typeof o==='object' && !Array.isArray(o) &&
      Object.keys(o).length===keys.length && keys.every(k=>Object.hasOwn(o,k)))
  }
  function text(v,length,required=true) {
    check(typeof v==='string' && v.length<=length && (!required || v.trim()) &&
      !/[\x00-\x09\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/u.test(v) &&
      !/(?:\b(?:msy|sk)[-_][a-z0-9_-]{12,}|(?:api[-_ ]?key|authorization)\s*[:=]|\bbearer\s+\S+|https?:\/\/|[a-z]:[\\/]|file:\/\/)/i.test(v),
      'Use plain text without links, paths or credentials. Check the length.')
    return v
  }
  function parse(raw) {
    check(typeof raw==='string' && new TextEncoder().encode(raw).length<=maxFile, 'Choose JSON up to 512 KiB.')
    let data
    try { data=JSON.parse(raw) } catch {throw Error('Choose valid JSON.')}
    const stack=[]
    for (const [token] of raw.matchAll(/"(?:\\.|[^"\\])*"(?:\s*:)?|[{}[\]]/gu)) {
      if (token==='{'||token==='[') stack.push(new Set())
      else if (token==='}'||token===']') stack.pop()
      else if (token.endsWith(':')) {
        const key=JSON.parse(token.slice(0,-1))
        check(!stack.at(-1).has(key),'Duplicate JSON field.')
        stack.at(-1).add(key)
      }
      check(stack.length<=12,'Too many nested fields.')
    }
    return data
  }
  function validateTask(task) {
    exact(task,'id status progress')
    check(/^[a-z0-9_-]+$/i.test(text(task.id,100)) && phases.includes(task.status) &&
      ((task.progress===null && receipts.includes(task.status)) ||
       (Number.isFinite(task.progress) && task.progress>=0 && task.progress<=100)),'Invalid task snapshot.')
  }
  function validate(book) {
    exact(book,'format caps jobs')
    check(book.format===format && Array.isArray(book.jobs) && book.jobs.length<=64)
    exact(book.caps,'batch job reserve')
    check(Object.values(book.caps).every(n=>whole(n)),'Use whole credit limits from 0 to 1,000,000.')
    const ids=new Set(), tasks=new Set(), briefs=new Set()
    for (const j of book.jobs) {
      exact(j,'args reviewed task asset verdict note')
      const a=j.args
      exact(a,'request_id prompt ai_model topology target_polycount')
      check(/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(text(a.request_id,36))
        && !ids.has(a.request_id),'Invalid or duplicate request ID.')
      ids.add(a.request_id)
      check(Object.hasOwn(models,a.ai_model) && typeof a.ai_model==='string' && typeof a.topology==='string'
        && Object.hasOwn(models[a.ai_model],a.topology) && whole(a.target_polycount,100,models[a.ai_model][a.topology]),
        'Choose a supported topology and face count for the selected model.')
      const signature=JSON.stringify([text(a.prompt,800).trim().replace(/\s+/g,' ').toLowerCase(),
        a.ai_model,a.topology,a.target_polycount])
      check(!briefs.has(signature),'This prototype already exists. Check its request ID before planning more work.')
      briefs.add(signature)
      check(typeof j.reviewed==='boolean' && ['Pending','Accept','Adjust','Reject'].includes(j.verdict))
      text(j.note,1000,!['Pending','Accept'].includes(j.verdict))
      if (j.task) {
        validateTask(j.task)
        check(!tasks.has(j.task.id),'That task is already linked to another prototype.')
        tasks.add(j.task.id)
      } else check(j.task===null)
      if (j.asset) {
        exact(j.asset,'sha256 vertices triangles bytes')
        check(j.task?.status==='SUCCEEDED' && /^[0-9a-f]{64}$/.test(text(j.asset.sha256,64))
          && whole(j.asset.bytes,28,12*1024*1024) && whole(j.asset.vertices,1) && whole(j.asset.triangles,1))
      } else check(j.asset===null && j.verdict==='Pending','Choose a local GLB before reviewing a result.')
    }
    check(new TextEncoder().encode(JSON.stringify(book)).length<=maxFile,'Save fewer prototypes in one batch.')
    return book
  }
  const empty=()=>({format,caps:{job:0,batch:0,reserve:0},jobs:[]})
  function update(book,change) {
    const copy=structuredClone(book)
    change(copy)
    return validate(copy)
  }
  function add(book,prompt,ai_model,topology,target_polycount) {
    const args={request_id:crypto.randomUUID(),prompt:prompt.trim(),ai_model,topology,target_polycount}
    return update(book,b=>b.jobs.push({args,reviewed:false,task:null,asset:null,verdict:'Pending',note:''}))
  }
  // A local balance snapshot can inform planning. It never grants permission.
  function prices(raw) {
    const d=parse(raw)
    check(whole(d?.balance) && d?.prices?.geometry && typeof d.prices.geometry==='object',
      'Choose a Meshy get_balance result with whole credits and geometry prices.')
    const geometry={}
    for(const model of Object.keys(models)){
      if(Object.hasOwn(d.prices.geometry,model)) {
        const n=d.prices.geometry[model]
        check(whole(n,1),'Invalid geometry price.')
        geometry[model]=n
      }
    }
    check(Object.keys(geometry).length,'No supported model prices in this snapshot.')
    return {balance:d.balance,geometry}
  }
  function estimate(book,quote) {
    validate(book)
    const jobs=book.jobs.filter(j=>!j.task && j.reviewed)
    check(jobs.length,'Review at least one unsubmitted prototype.')
    check(whole(quote?.balance) && quote.geometry,'Import a price snapshot to plan this batch.')
    const {batch,job,reserve}=book.caps
    const items=jobs.map(j=>{
      const credits=quote.geometry[j.args.ai_model]
      check(whole(credits,1),'An exact model price is missing. No default price is assumed.')
      return {args:structuredClone(j.args),credits}
    })
    const total=items.reduce((n,item)=>n+item.credits,0)
    const issue=items.some(item=>item.credits>job)?'Above the per-job limit.':
      total>batch?'Above the batch limit.':
      total+reserve>quote.balance?'Would use reserved or unavailable credits.':''
    return {items,total,issue}
  }
  function sheet(book,quote) {
    const {items,total,issue}=estimate(book,quote)
    check(!issue,issue)
    return {format:'meshy-proposal/1',tool:'text_to_3d_preview',authorization:false,
      permittedSpend:0,estimateSource:'Unverified local snapshot',estimatedCredits:total,
      planningLimits:{...book.caps},items}
  }
  function status(book,index,raw) {
    const d=parse(raw), j=book.jobs[index]
    const native=d?.format==='meshy-v2-receipt/1'
    if(native){
      exact(d,'format request_id task_id status progress')
      check(j && j.args.request_id===d.request_id && !receipts.includes(d.status),
        'Choose the receipt for this exact request ID.')
    } else check(j && d?.task_type==='text-to-3d-preview','Choose a text-to-3D preview task.')
    const receipt=receipts.includes(d.status) && !Object.hasOwn(d,'progress')
    if(receipt)exact(d,'task_id task_type status')
    const next={id:d.task_id,status:d.status,progress:receipt?null:d.progress}
    validateTask(next)
    const previous=j.task
    check(native || receipt || ((previous && d.prompt==null || d.prompt===j.args.prompt) &&
      (previous && d.ai_model==null || d.ai_model===j.args.ai_model) &&
      (d.topology==null || d.topology===j.args.topology) && d.textured!==true),
      'The first snapshot must match the prompt and geometry model. Check topology and texture settings.')
    if (previous) {
      check(previous.id===next.id && !terminal.includes(previous.status) &&
        phases.indexOf(previous.status)<=phases.indexOf(next.status) &&
        (terminal.includes(next.status) || previous.progress===null ||
         (next.progress!==null && next.progress>=previous.progress)),
        'Check the task ID. Earlier or completed task states cannot be replaced.')
    }
    return update(book,b=>{b.jobs[index].task=next})
  }
  async function attach(book,index,bytes) {
    check(book.jobs[index]?.task?.status==='SUCCEEDED','Choose a successful task first.')
    const model=glbPreview.parse(bytes)
    const sha256=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),
      n=>n.toString(16).padStart(2,'0')).join('')
    const asset={sha256,bytes:bytes.byteLength,vertices:model.vertices,triangles:model.triangles}
    check(!book.jobs[index].asset || book.jobs[index].asset.sha256===sha256,
      'Choose the original GLB for this review. Its digest has changed.')
    return {model,book:update(book,b=>{b.jobs[index].asset=asset})}
  }
  function restore(raw) {
    const book=validate(parse(raw))
    for(const job of book.jobs)job.reviewed=false
    return book
  }
  return {maxFile,models,empty,add,restore,update,prices,estimate,sheet,status,attach}
})()

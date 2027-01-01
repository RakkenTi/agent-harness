'use strict'
globalThis.ReviewSet=(()=>{
  const MiB=1024*1024, maxBytes=16*MiB, maxItems=24, format='creative-set/1'
  const types={
    'agent-scene/1':['Scene report','studio','nodes',2],
    'agent-renders/1':['Render history','studio','jobs',2],
    'agent-feedback/1':['Studio feedback',null,'notes',2],
    'agent-scene-edit/1':['Editor proposal',null,'edits',1],
    'voice-studio/1':['Voice session','voice','cues',4],
    'meshy-prototypes/1':['Meshy batch','meshy','jobs',.5],
    'meshy-proposal/1':['Meshy proposal',null,'items',.5],
    'game-wiki/1':['Wiki snapshot','wiki','entries',8],
    'game-wiki-archive/1':['Private wiki archive','wiki','pages',8]
  }
  const encode=s=>new TextEncoder().encode(s)
  function check(ok,message='Check the review set format.'){if(!ok)throw Error(message)}
  function parse(raw) {
    let data
    try {data=JSON.parse(raw)} catch {throw Error('Choose a valid UTF-8 JSON document.')}
    const stack=[]
    for(const [token] of raw.matchAll(/"(?:\\.|[^"\\])*"(?:\s*:)?|[{}[\]]/gu)){
      if(token==='{'||token==='[')stack.push(new Set())
      if(token==='}'||token===']')stack.pop()
      if(token.endsWith(':')){
        const key=JSON.parse(token.slice(0,-1))
        check(key.length<=256 && !stack.at(-1).has(key),'Duplicate or oversized JSON field.')
        stack.at(-1).add(key)
      }
      check(stack.length<=32 && (!stack.length || stack.at(-1).size<=1024),'Document structure exceeds the review limits.')
    }
    check(typeof data?.format==='string','Choose a report, proposal, session or review set.')
    return data
  }
  function clean(data){
    const stack=[data]
    let count=0
    while(stack.length){
      const value=stack.pop()
      check(++count<=250000,'Too many values in a review document.')
      if(value && typeof value==='object'){
        check(!Array.isArray(value)||value.length<=50000,'Too many items in a review document.')
        for(const key in value) {
          check(!/^(?:authorization|api[-_]?key|access[-_]?token|refresh[-_]?token|password|cookie|private[-_]?key)$/i.test(key)
            || (key==='authorization' && value[key]===false),'Remove credential fields before adding this document.')
          stack.push(value[key])
        }
      } else if(typeof value==='string')check(!/(?:\b(?:msy|sk)[-_][a-z0-9_-]{12,}|\bbearer\s+\S+|\b(?:api[-_ ]?key|authorization)\s*[:=]|-----BEGIN [A-Z ]*PRIVATE KEY-----)/i.test(value),
        'Remove possible credentials before adding this document.')
    }
  }
  async function documentRecord(raw,data,expected){
    check(typeof data.format==='string' && Object.hasOwn(types,data.format),'Unsupported document type. Nested sets are unavailable.')
    const [label,tool,key,limit]=types[data.format]
    const bytes=encode(raw)
    check(bytes.length<=limit*MiB && Array.isArray(data[key]),'Check this document’s type and file size.')
    if(data.format==='meshy-proposal/1')check(data.authorization===false && data.permittedSpend===0)
    clean(data)
    const digest=await crypto.subtle.digest('SHA-256',bytes)
    const sha256=Array.from(new Uint8Array(digest),n=>n.toString(16).padStart(2,'0')).join('')
    check(expected===undefined || expected===sha256,'A saved document does not match its SHA-256. Keep the original set.')
    return {raw,sha256,label,tool,bytes:bytes.length,count:data[key].length,key}
  }
  function pack(records){
    check(records.length>0 && records.length<=maxItems,'Choose 1 to 24 documents.')
    const raw=JSON.stringify({format,documents:records.map(({raw,sha256})=>({raw,sha256}))})
    check(encode(raw).length<=maxBytes,'The saved set would exceed 16 MiB. Split the set.')
    return raw
  }
  async function collect(existing,files){
    check(files.length>0 && files.length<=maxItems && files.reduce((s,f)=>s+f.size,0)<=maxBytes,
      'Choose up to 24 JSON files totalling at most 16 MiB.')
    const byHash=new Map(existing.map(item=>[item.sha256,item]))
    let size=existing.reduce((s,i)=>s+i.bytes,0)
    const add=record=>{
      if(byHash.has(record.sha256))return
      size+=record.bytes
      byHash.set(record.sha256,record)
      check(size<=maxBytes && byHash.size<=maxItems,'The combined set exceeds 24 files or 16 MiB.')
    }
    for(const file of files){
      check(file.name.toLowerCase().endsWith('.json'),'Select JSON files only.')
      const raw=new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(await file.arrayBuffer())
      const data=parse(raw)
      if(data.format===format){
        check(Object.keys(data).length===2 && Array.isArray(data.documents) &&
          data.documents.length>0 && data.documents.length<=maxItems)
        for(const item of data.documents){
          check(typeof item?.raw==='string' && typeof item.sha256==='string' && Object.keys(item).length===2)
          add(await documentRecord(item.raw,parse(item.raw),item.sha256))
        }
      }else add(await documentRecord(raw,data))
    }
    const records=[...byHash.values()]
    pack(records)
    return records
  }
  return {pack,collect}
})()

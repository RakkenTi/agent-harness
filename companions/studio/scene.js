'use strict'
;(() => {
  function requireValue(ok, why = 'Unsupported or incomplete scene report.') {
    if (!ok) throw Error(why)
  }
  const text = v => typeof v === 'string' && v.length && v.length <= 1024 && !/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/.test(v)
  const vec = v => Array.isArray(v) && [2,3].includes(v.length) && v.every(x=>Number.isFinite(x)&&Math.abs(x)<=1e24)
  const rules = {
    position: [-100000, 100000, 'Position'],
    rotation: [-6.283185, 6.283185, 'Rotation · radians'],
    locationKeys: [-100000, 100000, 'Position keys · linear'],
    rotationKeys: [-6.283185, 6.283185, 'XYZ rotation keys · radians'],
    scale: [0.001, 1000, 'Scale'],
    meshScale: [0.001, 1000, 'Scale mesh about its local origin'],
    baseColor: [0, 1, 'Principled base color · linear RGBA'],
    metallic: [0, 1, 'Metallic'],
    roughness: [0, 1, 'Roughness'],
    lightColor: [0, 1, 'Light color · linear RGB'],
    radius: [0, 10000, 'Shadow radius'],
    color: [0, 1, 'Base color · linear RGBA'],
    lens: [1, 500, 'Lens · mm'],
    orthoScale: [.001, 100000, 'Orthographic scale'],
    shift: [-2, 2, 'Lens shift'],
    clip: [.0001, 1000000, 'Clipping planes'],
    useDOF: [null, null, 'Depth of field'],
    focusDistance: [.001, 100000, 'Focus distance'],
    fStop: [.1, 128, 'Aperture · f-stop'],
    activeCamera: [null, null, 'Scene camera'],
    energy: [0, 1000000, 'Light energy'],
    keyframe: [-1048574, 1048574, 'Key position at current frame'],
    marker: [-1048574, 1048574, 'Timeline marker'],
  }
  function frameTrace(t){
    // Legacy reports have no engine frame numbers. Do not infer a frame
    // number from the gameplay offset or a graphical capture.
    if(!t || t.processFrames===undefined)return []
    const numbers=t.processFrames,intervals=t.frameIntervalsUs
    const integer=value=>Number.isSafeInteger(value)&&value>=0&&value<=2147483647
    requireValue(Array.isArray(numbers)&&Array.isArray(intervals)&&numbers.length===t.frames&&
      intervals.length===t.frames&&t.frames>0&&t.frames<=600&&intervals.every(integer)&&
      numbers.every((frame,i)=>integer(frame)&&(!i||frame>numbers[i-1])))
    let total=0
    const trace=numbers.map((frame,index)=>{
      total+=intervals[index]
      return {frame,elapsedMs:total/1000,durationMs:intervals[index]/1000}
    })
    const sorted=intervals.slice().sort((a,b)=>a-b)
    requireValue(t.elapsedMs===total/1000&&t.worstFrameMs===sorted.at(-1)/1000&&
      Math.abs(t.meanFrameMs-t.elapsedMs/t.frames)<1e-6&&
      [50,95,99].every(p=>t['p'+p+'FrameMs']===sorted[Math.ceil(p*t.frames/100)-1]/1000)&&
      (t.status!=='passed'||(t.frames===t.requestedFrames&&total<=30000000&&t.samples.length===Math.floor(t.frames/30)))&&
      t.samples.every((sample,i)=>{
        const row=trace[(i+1)*30-1]
        return row&&row.frame===sample.frame&&row.elapsedMs===sample.elapsedMs
      }),'The frame timings do not agree with the measured playtest.')
    return trace
  }
  function validateTest(info){
    const t=info.playtest
    if(t==null)return
    const count=v=>Number.isSafeInteger(v)&&v>=0
    const ms=v=>Number.isFinite(v)&&v>=0
    const size=v=>Array.isArray(v)&&v.length===2&&v.every(count)
    const digest=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v)
    const list=(items,check)=>Array.isArray(items)&&items.length<=1024&&items.every(check)
    requireValue(info.engine==='godot'&&t.format==='agent-playtest/1'&&
      ['passed','failed','incomplete'].includes(t.status)&&typeof t.headless==='boolean'&&
      digest(t.sceneSha256)&&[t.requestedSize,t.windowSize,t.viewportSize].every(size)&&
      [t.frames,t.errorCount,t.warningCount].every(count)&&
      [t.meanFrameMs,t.worstFrameMs,t.elapsedMs].every(v=>v==null||ms(v))&&
      list(t.checks,c=>text(c.name)&&typeof c.ok==='boolean'&&typeof c.detail==='string')&&
      list(t.errors,e=>typeof e.script==='string'&&Number.isSafeInteger(e.line))&&
      list(t.samples,s=>count(s.frame)&&ms(s.elapsedMs)&&count(s.nodeCount)&&count(s.objects))&&
      list(t.screenshots,s=>count(s.frame)&&s.mime==='image/png'&&digest(s.sha256)&&text(s.path)&&
        [s.width,s.height,s.bytes].every(v=>count(v)&&v>0)))
    if(t.status==='passed') requireValue(!t.errorCount&&t.checks.length>0&&t.checks.every(c=>c.ok)&&t.frames>0)
    if(t.layouts!=null){
      const control=c=>text(c?.path)&&['inside','hidden','outside','partial','clipped','invalid','empty','missing'].includes(c.state)&&
        (c.bounds==null?['hidden','invalid','missing'].includes(c.state):
          Array.isArray(c.bounds)&&c.bounds.length===4&&c.bounds.every(n=>Number.isFinite(n)&&Math.abs(n)<=1e9))
      requireValue(list(t.layouts,r=>count(r.frame)&&count(r.controls)&&
        [r.windowSize,r.requestedSize,r.viewportSize].every(size)&&
        (r.required==null||control(r.required))&&list(r.issues,control)&&r.issues.length<=128)&&t.layouts.length<=2)
    }
    requireValue([t.p50FrameMs,t.p95FrameMs,t.p99FrameMs].every(v=>v==null||ms(v)))
    if(t.videoRequested!=null)requireValue(typeof t.videoRequested==='boolean')
    if(t.video!=null) {
      const v=t.video
      requireValue(t.videoRequested===true && !t.headless && text(v.path) && v.mime==='video/webm' &&
        v.codec==='vp8' && digest(v.sha256) && count(v.bytes) && v.bytes>0 && v.bytes<=16*1024*1024 &&
        [v.width,v.height].every(n=>count(n)&&n>0&&n<=640) && typeof v.complete==='boolean' &&
        count(v.durationMs) && v.durationMs>0 && v.durationMs<=30000 &&
        list(v.frames,(f,i)=>count(f.frame) && count(f.elapsedMs) && f.elapsedMs<v.durationMs &&
          (!i?f.elapsedMs===0:f.elapsedMs>v.frames[i-1].elapsedMs && f.frame>v.frames[i-1].frame)) &&
        v.frames.length>=2 && v.frames.length<=100)
    }
  }
  async function parse(file) {
    requireValue(file.size > 0 && file.size <= 2 * 1024 * 1024, 'Use a scene report of up to 2 MiB.')
    const bytes = await file.arrayBuffer()
    const info = JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes))
    requireValue(info?.format === 'agent-scene/1' && ['blender','godot'].includes(info.engine) &&
      text(info.scene) && text(info.version) && Array.isArray(info.nodes) && info.nodes.length <= 4096 &&
      Number.isSafeInteger(info.frame))
    validateTest(info)
    const digest = await crypto.subtle.digest('SHA-256',bytes)
    const sha = Array.from(new Uint8Array(digest), b=>b.toString(16).padStart(2,'0')).join('')
    const nodes = new Map()
    for (const n of info.nodes) {
      const id = info.engine === 'godot' ? n?.path : n?.name
      requireValue(text(id) && text(n.name) && text(n.type) && !nodes.has(id))
      requireValue(n.parent == null || text(n.parent))
      requireValue(n.position == null || vec(n.position))
      requireValue(n.worldPosition == null || vec(n.worldPosition))
      const permissions = info.engine === 'godot' ? (n.editable && !info.playtest ? ['position'] : []) :
        (Array.isArray(n.ops) ? n.ops.filter(k=>typeof k === 'string' && Object.hasOwn(rules,k)) : [])
      const ops = permissions.filter(k=>k !== 'position' || (n.editable !== false && vec(n.position)))
      for(const op of ops) {
        if(['lens','orthoScale','shift','clip','useDOF','focusDistance','fStop','activeCamera'].includes(op)){
          requireValue(n.type==='CAMERA' && ['PERSP','ORTHO'].includes(n.projection))
          if(op==='lens') requireValue(n.projection==='PERSP')
          if(op==='orthoScale') requireValue(n.projection==='ORTHO')
          if(['useDOF','focusDistance','fStop'].includes(op))
            requireValue(n.projection==='PERSP' && n.manualFocus===true && typeof n.useDOF==='boolean')
          if(op==='activeCamera') requireValue(n.activeCamera===false && info.camera!==id)
        }
        if(track(op)) {
          const xyz=n[track(op)]
          requireValue(vec(xyz)&&xyz.length===3&&info.frame>=-1048574&&info.frame<1048574)
        }
        const arity={meshScale:3,baseColor:4,metallic:1,roughness:1,lightColor:3,radius:1,
          clip:2,shift:2,lens:1,orthoScale:1,focusDistance:1,fStop:1}[op]
        if(!arity)continue
        const value=op==='meshScale'?[1,1,1]:n[op]
        requireValue(arity===1?Number.isFinite(value):Array.isArray(value)&&value.length===arity&&value.every(Number.isFinite))
      }
      if(info.engine==='blender'&&Array.isArray(info.ops)&&info.ops.includes('marker')&&!ops.includes('marker')) ops.push('marker')
      nodes.set(id,{...n,id,ops:[...new Set(ops)]})
    }
    return {sha, name:file.name, info, nodes, trace:frameTrace(info.playtest), edits:[], saved:true}
  }
  function track(op) {
    return op==='locationKeys'?'position':op==='rotationKeys'?'rotation':null
  }
  function current(r,n,op) {
    if(track(op)){
      const {frame}=r.info
      return [[frame,...n[track(op)]],[Math.min(1048574,frame+24),...n[track(op)]]]
    }
    if (op==='keyframe'||op==='marker') return [r.info.frame]
    if (op==='meshScale') return [1,1,1]
    if (op==='color' && !n.color) return [1,1,1,1]
    if (Array.isArray(n[op])) return n[op].length <= 4 && n[op].length ? n[op] : [null]
    return [n[op]]
  }
  function stage(r,id,op,values,marker='') {
    const n = r.nodes.get(id)
    requireValue(n && n.ops.includes(op), 'This property is unavailable in the report.')
    const [min,max] = rules[op]
    const initial = current(r,n,op)
    const allowed=x=>Number.isFinite(x)&&x>=min&&x<=max
    requireValue(Array.isArray(values))
    if(op==='activeCamera'){
      requireValue(values.length===1 && values[0]===true,'Confirm the new scene camera.')
      requireValue(!r.edits.some(e=>e.op===op && e.target!==id),'Remove the previous camera selection first.')
    }else if(op==='useDOF'){
      requireValue(values.length===1 && typeof values[0]==='boolean','Choose whether to enable depth of field.')
    }else if(track(op)){
      const frame=r.info.frame
      requireValue(Array.isArray(values)&&values.length>=2&&values.length<=8&&values.every((v,i)=>
        Array.isArray(v)&&v.length===4&&Number.isInteger(v[0])&&v[0]<=Math.min(1048574,frame+10000)&&
        (i?v[0]>values[i-1][0]:v[0]===frame)&&v.slice(1).every(allowed)),
        'Use 2–8 increasing whole frames within 10,000 frames of the current frame. Check XYZ ranges.')
    }else requireValue(initial.every(Number.isFinite) && values.length === initial.length &&
      values.every(allowed), 'Check values and allowed ranges.')
    if(op==='clip') requireValue(Math.fround(values[0])<Math.fround(values[1]),
      'The far plane must be beyond the near plane at Blender precision.')
    const target = op==='marker'?marker.trim():id
    if(op==='marker') requireValue(text(target) && new TextEncoder().encode(target).length <= 63 && !r.info.markers?.some(m=>(m.name||m)===target) && Number.isInteger(values[0]),'Choose a new marker name up to 63 UTF-8 bytes and a whole frame.')
    if(op==='keyframe') requireValue(values[0] === r.info.frame)
    const next = r.edits.filter(x=>x.target!==target || x.op!==op)
    if(op==='marker') requireValue((r.info.markers?.length||0)+next.filter(x=>x.op==='marker').length<512,
      'The scene can contain up to 512 markers.')
    const conflicts=(key,other)=>track(key) && (track(key)===other || key==='locationKeys'&&other==='keyframe')
    requireValue(!next.some(x=>x.target===target&&(conflicts(op,x.op)||conflicts(x.op,op))),
      'Remove the conflicting property or animation edit for this object first.')
    requireValue(next.length < (r.info.engine === 'godot'?1:16),'Save the existing proposal and clear its edits before starting another.')
    next.push({op,target,value:track(op)?values.map(v=>v.slice()):values.length === 1 ? values[0] : values.slice()})
    r.edits = next
    r.saved = false
  }
  function proposal(r) {
    requireValue(r.edits.length,'Stage a change first.')
    const {engine,version,scene} = r.info
    return {format:'agent-scene-edit/1',engine,version,scene,sourceSha256:r.sha,edits:r.edits}
  }
  function sorted(node) {
    return JSON.stringify(node,(_key,value)=>value&&typeof value==='object'&&!Array.isArray(value)?Object.fromEntries(Object.keys(value).sort().map(key=>[key,value[key]])):value)
  }
  function compare(r,before) {
    const delta = new Map()
    if (before) {
      for (const [id,node] of r.nodes) {
        const previous = before.nodes.get(id)
        if (!previous) delta.set(id,'Added')
        else if(sorted(node)!==sorted(previous)) delta.set(id,'Changed')
      }
      for (const id of before.nodes.keys()) if(!r.nodes.has(id)) delta.set(id,'Removed')
    }
    return delta
  }
  globalThis.sceneReview = {parse, rules, track, current, stage, proposal, compare}
})()

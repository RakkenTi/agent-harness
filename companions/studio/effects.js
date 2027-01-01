'use strict'
// Fixed preview primitives. Input is never passed to a code or GPU compiler.
globalThis.studioEffects = (() => {
  function check(ok,message='Unsupported shader. Use a canvas_item fragment with a single vec4 COLOR expression.') {
    if(!ok) throw Error(message)
  }
  const clamp=(v,lo,hi)=>Math.max(lo,Math.min(hi,v))
  const operations={
    sin:Math.sin,cos:Math.cos,abs:Math.abs,floor:Math.floor,fract:n=>n-Math.floor(n),
    min:(a,b)=>Math.min(a,b),max:(a,b)=>Math.max(a,b),step:(a,b)=>b<a?0:1,
    clamp,mix:(a,b,t)=>a+(b-a)*t,
    smoothstep:(a,b,x)=>{const t=clamp((x-a)/(b-a),0,1);return t*t*(3-2*t)}
  }
  const number=/^(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)$/
  function shader(source) {
    check(source.length<=16384)
    const tokens=[]
    const token=/\s+|\/\/[^\n\r]*|[A-Za-z_][A-Za-z_0-9]*|[0-9]+(?:\.[0-9]*)?|\.[0-9]+|[(){}.,;=+\-*/]/y
    for(let i=0;i<source.length;) {
      token.lastIndex=i
      const found=token.exec(source)
      check(found && tokens.length<192)
      if(!found[0].startsWith('//')&&found[0].trim())tokens.push(found[0])
      i=token.lastIndex
    }
    let at=0,complexity=0
    const need=(...list)=>list.forEach(word=>check(tokens[at++]===word))
    need('shader_type','canvas_item',';','void','fragment','(',')','{','COLOR','=','vec4','(')
    let x,y,time
    function part() {
      check(++complexity<=64)
      const name=tokens[at++]
      if(name==='-'){const value=part();return ()=>-value()}
      if(name==='('){const value=sum();need(')');return value}
      if(name==='TIME')return ()=>time
      if(name==='UV'){
        need('.')
        const axis=tokens[at++]
        check(axis==='x'||axis==='y')
        return axis==='x'?()=>x:()=>y
      }
      if(number.test(name)) {
        const value=Number(name)
        check(value<=10000)
        return ()=>value
      }
      check(Object.hasOwn(operations,name))
      const fn=operations[name]
      need('(')
      const a=sum()
      let b,c
      if(fn.length>=2){need(',');b=sum()}
      if(fn.length===3){need(',');c=sum()}
      need(')')
      return c?()=>fn(a(),b(),c()):b?()=>fn(a(),b()):()=>fn(a())
    }
    function product() {
      let value=part()
      while(tokens[at]==='*'||tokens[at]==='/'){
        const a=value,op=tokens[at++],b=part()
        value=op==='*'?()=>a()*b():()=>a()/b()
      }
      return value
    }
    function sum() {
      let value=product()
      while(tokens[at]==='+'||tokens[at]==='-'){
        const a=value,op=tokens[at++],b=product()
        value=op==='+'?()=>a()+b():()=>a()-b()
      }
      return value
    }
    const channels=[sum()]
    while(tokens[at]===','){need(',');channels.push(sum())}
    need(')',';','}')
    check(at===tokens.length&&channels.length===4)
    const width=160,height=90
    return {width,height,description:'Canvas fragment · 160 × 90 · CPU sample · RGBA',
      draw(ctx,frame){
        const image=ctx.createImageData(width,height)
        time=frame/24
        let i=0
        for(let row=0;row<height;row++){
          y=(row+.5)/height
          for(let column=0;column<width;column++){
            x=(column+.5)/width
            for(let c=0;c<4;c++) {
              const v=channels[c]()
              check(Number.isFinite(v),'The fragment produced a nonfinite color. Check division and ranges.')
              image.data[i++]=v*255
            }
          }
        }
        ctx.putImageData(image,0,0)
      }}
  }

  // Read a flat text subset of .tscn. Never resolve resource or script paths.
  const sceneProblem='Choose a Godot 4 text scene with local 2D rectangles, labels, CPU particles or a character.'
  const valid=ok=>check(ok,sceneProblem)
  function scalar(raw,lo=-8192,hi=8192){
    valid(typeof raw==='string'&&/^-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:e[+-]?[0-9]+)?$/i.test(raw))
    const n=Number(raw)
    valid(n>=lo&&n<=hi)
    return n
  }
  function tuple(raw,type,length,lo,hi){
    valid(raw.startsWith(type+'(')&&raw.endsWith(')'))
    const parts=raw.slice(type.length+1,-1).split(',')
    valid(parts.length===length)
    return parts.map(s=>scalar(s.trim(),lo,hi))
  }
  const vector=raw=>tuple(raw,'Vector2',2)
  function color(raw){
    const [r,g,b,a]=tuple(raw,'Color',4,0,1)
    return 'rgba('+[r*255,g*255,b*255,a].join(',')+')'
  }
  function particles(props){
    const num=(key,fallback,lo,hi)=>props.has(key)?scalar(props.get(key),lo,hi):fallback
    const amount=num('amount',8,1,512),life=num('lifetime',1,.01,60)
    valid(Number.isInteger(amount))
    const [gx,gy]=vector(props.get('gravity')??'Vector2(0, 980)')
    const [dx,dy]=vector(props.get('direction')??'Vector2(1, 0)')
    const angle=Math.atan2(dy,dx),spread=num('spread',45,0,180)*Math.PI/180
    const low=num('initial_velocity_min',0,0,4096),high=num('initial_velocity_max',low,low,4096)
    const size=num('scale_amount_min',1,0,256),max=num('scale_amount_max',size,size,256)
    const burst=num('explosiveness',0,0,1),once=props.get('one_shot')==='true'
    const tint=color(props.get('color')??'Color(1,1,1,1)')
    // Stable sample sequence for scrubbing and comparing versions.
    let seed=413
    const random=()=>((seed=Math.imul(seed,1664525)+1013904223>>>0)/4294967296)
    const points=Array.from({length:amount},(_,i)=>{
      const speed=low+random()*(high-low),theta=angle+(2*random()-1)*spread
      return {start:i*life*(1-burst)/amount,vx:speed*Math.cos(theta),vy:speed*Math.sin(theta),size:size+random()*(max-size)}
    })
    return {amount,area:amount*Math.ceil(max+1)**2,paint(ctx,x,y,time){
      ctx.fillStyle=tint
      for(const p of points){
        const age=time-p.start
        if(age<0||(once&&age>=life))continue
        const t=age%life
        ctx.fillRect(x+p.vx*t+gx*t*t/2-p.size/2,y+p.vy*t+gy*t*t/2-p.size/2,p.size,p.size)
      }
    }}
  }
  function scene(source,portrait=false,positions=[[0,0]]){
    const lines=source.trim().split(/\r?\n/,4097)
    valid(lines.length<=4096&&/^\[gd_scene\b[^\]]*\bformat=3(?:\s|\])/.test(lines.shift()))
    const nodes=[],shapes=new Map()
    let current
    for(const raw of lines){
      valid(raw.length<=4096)
      const line=raw.trim()
      // Multiline strings can contain apparent node declarations.
      let quoted=false
      for(let i=0;i<line.length;i++){
        if(quoted&&line[i]==='\\')i++
        else if(line[i]==='"')quoted=!quoted
        else if(!quoted&&line[i]===';')break
      }
      valid(!quoted)
      if(line.startsWith('[')){
        current=null
        const node=/^\[node name="([^"\\/\x00-\x1f]{1,128})" type="([A-Za-z0-9_]{1,80})"(?: parent="([^"\\]{1,512})")?/.exec(line)
        const shape=/^\[sub_resource type="RectangleShape2D" id="([A-Za-z0-9_-]+)"\]/.exec(line)
        if(node){
          valid(nodes.length<256)
          current=new Map()
          nodes.push({name:node[1],type:node[2],parent:node[3],props:current})
        }else if(shape){
          valid(!shapes.has(shape[1]))
          current=new Map()
          shapes.set(shape[1],current)
        }
      }else if(current&&line.includes(' = ')){
        const i=line.indexOf(' = '),key=line.slice(0,i)
        valid(!current.has(key))
        current.set(key,line.slice(i+3))
      }
    }
    const width=portrait?360:640,height=portrait?640:360,tree=new Map(),draws=[],walls=[]
    let player,body,count=0,omitted=0,area=0
    for(const {name,type,parent,props} of nodes){
      const root=parent===undefined,ancestor=type==='CanvasLayer'?{}:tree.get(parent)
      const path=root?'.':parent==='.'?name:parent+'/'+name
      valid(!tree.has(path))
      if(!root&&!ancestor){omitted++;continue}
      if(props.get('visible')==='false')continue
      if(props.get('position')?.startsWith('Vector3(')){omitted++;continue}
      const [dx,dy]=vector(props.get('position')??'Vector2(0,0)')
      const edge=(key,size)=>scalar(props.get('offset_'+key)??'0')+size*scalar(props.get('anchor_'+key)??'0',0,1)
      const parentW=ancestor?.w??width,parentH=ancestor?.h??height
      const left=edge('left',parentW),top=edge('top',parentH)
      const x=(ancestor?.x??0)+dx+left,y=(ancestor?.y??0)+dy+top
      const node={x,y,type,mobile:!!ancestor?.mobile}
      if(['Control','Label','ColorRect'].includes(type)){
        node.w=edge('right',parentW)-left
        node.h=edge('bottom',parentH)-top
      }
      tree.set(path,node)
      if(type==='CharacterBody2D'&&!player){
        player=node
        node.mobile=true
        draws.push({node,paint:(ctx,x,y)=>{ctx.fillStyle='#a8d4ff';ctx.fillRect(x-6,y-6,12,12)}})
      }else if(type==='CollisionShape2D'&&props.get('disabled')!=='true'){
        const id=/^SubResource\("([A-Za-z0-9_-]+)"\)$/.exec(props.get('shape'))?.[1]
        if(!shapes.has(id)){omitted++;continue}
        const [w,h]=vector(shapes.get(id).get('size')??'Vector2(20,20)')
        valid(w>0&&h>0)
        if(ancestor===player&&player&&!body)body={x,y,w,h}
        else if(ancestor?.type==='StaticBody2D')walls.push({x,y,w,h})
        else {omitted++;continue}
        draws.push({node,paint(ctx,x,y){ctx.strokeStyle='#92a5c4';ctx.strokeRect(x-w/2,y-h/2,w,h)}})
      }else if(type==='ColorRect'){
        const {w,h}=node
        if(w<=0||h<=0){omitted++;continue}
        area+=Math.min(w,width)*Math.min(h,height)
        const tint=color(props.get('color')??'Color(1,1,1,1)')
        draws.push({node,paint(ctx,x,y){ctx.fillStyle=tint;ctx.fillRect(x,y,w,h)}})
      }else if(type==='CPUParticles2D'&&props.get('emitting')!=='false'){
        const emitter=particles(props)
        count+=emitter.amount
        area+=emitter.area
        check(count<=1024,'Choose up to 1,024 particles across all emitters.')
        draws.push({node,paint:emitter.paint})
      }else if(type==='Label'&&/^"[^"\\]{1,256}"$/.test(props.get('text'))){
        const text=props.get('text').slice(1,-1)
        draws.push({node,paint(ctx,x,y){ctx.fillStyle='#f2f6ff';ctx.font='16px system-ui';ctx.fillText(text,x,y+16)}})
      }else if(!['Node2D','Node','Control','CanvasLayer','StaticBody2D'].includes(type))omitted++
    }
    valid(draws.length)
    check(area<=4*1024*1024,'Reduce the number or size of overlapping rectangles and particles.')
    if(player&&!body)body={...player,w:12,h:12}
    function step(frame,direction){
      if(positions[frame]&&!direction)return positions[frame]
      while(positions.length<=frame)positions.push(positions.at(-1))
      if(!body||!direction||!frame)return positions[frame]
      let [x,y]=positions[frame-1]
      const [dx,dy]=direction
      const clear=(x,y)=>!walls.some(w=>Math.abs(w.x-body.x-x)<(body.w+w.w)/2&&Math.abs(w.y-body.y-y)<(body.h+w.h)/2)
      for(let i=0;i<5;i++){
        if(dx&&clear(x+dx,y))x+=dx
        if(dy&&clear(x,y+dy))y+=dy
      }
      positions.length=frame
      positions.push([x,y])
      return [x,y]
    }
    return {width,height,player:!!player,description:'2D study · '+count+' particles · '+walls.length+
      ' static boxes · '+omitted+' unsupported nodes · Approximate layout and motion',
      rotate:()=>scene(source,!portrait,positions),
      reset(){positions.length=1},
      draw(ctx,frame,direction){
        ctx.fillStyle='#101723';ctx.fillRect(0,0,width,height)
        const [dx,dy]=step(frame,direction)
        for(const {node,paint} of draws)
          paint(ctx,node.x+(node.mobile?dx:0),node.y+(node.mobile?dy:0),frame/24)
        return player?[player.x+dx,player.y+dy]:null
      }}
  }
  return {scene,shader}
})()

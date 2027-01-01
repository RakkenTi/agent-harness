'use strict'
;(() => {
  const canvas = document.getElementById('canvas')
  const info = document.getElementById('mapInfo')
  let report, selected, activate, angle = 0, zoom = 1, points = []
  function draw() {
    const w = canvas.clientWidth, h = canvas.clientHeight
    if (!report || !w || !h || document.hidden) return
    const density = Math.min(devicePixelRatio || 1, 2)
    canvas.width = w * density
    canvas.height = h * density
    const ctx = canvas.getContext('2d')
    ctx.scale(density, density)
    const dim = report.nodes.get(selected)?.position?.length || 3
    const nodes = [...report.nodes.values()].filter(n => n.position?.length === dim)
    const world = nodes.every(n=>n.worldPosition?.length === dim)
    const godot = report.info.engine === 'godot'
    points = nodes.map(n => {
      const [a,b,c=0] = world ? n.worldPosition : n.position
      const horizontal = dim===2 || !godot ? b : c
      const height = godot ? b : c
      const x = Math.cos(angle)*a - Math.sin(angle)*horizontal
      const depth = Math.sin(angle)*a + Math.cos(angle)*horizontal
      return {id:n.id,parent:n.parent,x,y:dim===2?depth:depth*.48-height*.88}
    }).filter(p=>Number.isFinite(p.x)&&Number.isFinite(p.y))
    info.textContent = points.length ? dim+'D · '+(world?'World':'Local')+' positions · '+points.length+' nodes · '+Math.round(100*zoom)+'% zoom' : 'No positions in this layer.'
    if(!points.length) return
    const xs = points.map(p=>p.x), ys = points.map(p=>p.y)
    const x0 = Math.min(...xs), x1 = Math.max(...xs), y0 = Math.min(...ys), y1 = Math.max(...ys)
    const factor = zoom * Math.min((w-74)/Math.max(.001,x1-x0),(h-74)/Math.max(.001,y1-y0))
    const byId = new Map()
    for(const p of points) {
      p.x = w/2 + (p.x - (x0+x1)/2)*factor
      p.y = h/2 + (p.y - (y0+y1)/2)*factor
      byId.set(p.id,p)
    }
    ctx.fillStyle='#30333b'
    for(let x=w/2%24;x<w;x+=24) for(let y=h/2%24;y<h;y+=24) ctx.fillRect(x,y,1.4,1.4)
    ctx.strokeStyle = '#586272'
    ctx.beginPath()
    for(const p of points) {
      const parent = byId.get(p.parent)
      if(parent) {ctx.moveTo(parent.x,parent.y);ctx.lineTo(p.x,p.y)}
    }
    ctx.stroke()
    const ordered = points.filter(p=>p.id!==selected)
    if(byId.has(selected)) ordered.push(byId.get(selected))
    ctx.font = '13px "Segoe UI", system-ui'
    const labels=[]
    for(const {id,x,y} of ordered) {
      const active = id===selected
      ctx.fillStyle = active?'#b5d5ff':'#9ca6b6'
      ctx.beginPath()
      ctx.arc(x,y,active?6:4,0,2*Math.PI)
      ctx.fill()
      if(active) {ctx.strokeStyle='#86b6fc';ctx.beginPath();ctx.arc(x,y,11,0,Math.PI*2);ctx.stroke()}
      if(!active && points.length>32) continue
      const name=report.nodes.get(id).name.slice(0,36)
      const width=Math.min(ctx.measureText(name).width,w-30)
      const left=Math.min(Math.max(8,x-width/2),w-width-8), top=y>37?y-19:y+29
      if(!active && labels.some(t=>Math.abs(t.top-top)<20 && t.left<left+width+8 && t.right>left-8)) continue
      labels.push({left,top,right:left+width})
      ctx.fillStyle='#181a1f'
      ctx.fillRect(left-3,top-13,width+6,17)
      ctx.fillStyle=active?'#c6ddff':'#c1c8d4'
      ctx.fillText(name,left,top,w-30)
    }
  }
  function fit(){ angle=0; zoom=1; draw() }
  const rotate = sign=>{angle+=sign*Math.PI/12;draw()}
  const magnify = amount=>{zoom=Math.min(6,Math.max(.35,zoom*amount));draw()}
  document.getElementById('rotL').onclick=()=>rotate(-1)
  document.getElementById('rotR').onclick=()=>rotate(1)
  document.getElementById('fit').onclick=fit
  canvas.onkeydown=e=>{
    const handlers={ArrowLeft:()=>rotate(-1),ArrowRight:()=>rotate(1),'+':()=>magnify(1.2),'=':()=>magnify(1.2),'-':()=>magnify(1/1.2),Home:fit}
    if(Object.hasOwn(handlers,e.key)&&!e.ctrlKey&&!e.altKey&&!e.metaKey){e.preventDefault();handlers[e.key]()}
  }
  canvas.onclick=e=>{
    const distance=p=>Math.hypot(p.x-e.offsetX,p.y-e.offsetY)
    const hits=points.filter(p=>distance(p)<=15).sort((a,b)=>distance(a)-distance(b))
    if(hits.length) activate(hits[(hits.findIndex(p=>p.id===selected)+1)%hits.length].id)
  }
  new ResizeObserver(draw).observe(canvas)
  document.addEventListener('visibilitychange',draw)
  window.sceneMap = (r,id,select)=>{
    const reset=report!==r || report?.nodes.get(selected)?.position?.length!==r?.nodes.get(id)?.position?.length
    report=r; selected=id; activate=select
    if(reset) fit()
    else draw()
  }
})()

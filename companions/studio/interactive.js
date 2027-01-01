'use strict'
globalThis.interactiveReview=(()=>{
  const $=id=>document.getElementById(id)
  function el(tag,text){
    const node=document.createElement(tag)
    if(text!=null)node.textContent=text
    return node
  }
  function button(text,click){
    const b=el('button',text)
    b.type='button'
    b.onclick=click
    return b
  }
  const samples={
    Scene:['example.tscn','[gd_scene format=3]\n\n[sub_resource type="RectangleShape2D" id="Wall"]\nsize = Vector2(40, 200)\n\n[node name="Demo" type="Node2D"]\n\n[node name="Player" type="CharacterBody2D" parent="."]\nposition = Vector2(170, 210)\n\n[node name="Trail" type="CPUParticles2D" parent="Player"]\namount = 240\nlifetime = 1.8\ndirection = Vector2(0, -1)\nspread = 40\ngravity = Vector2(60, 130)\ninitial_velocity_min = 120.0\ninitial_velocity_max = 220.0\nscale_amount_min = 2.0\nscale_amount_max = 5.0\ncolor = Color(0.5, 0.9, 1, 0.8)\n\n[node name="Barrier" type="StaticBody2D" parent="."]\nposition = Vector2(320, 180)\n\n[node name="Bounds" type="CollisionShape2D" parent="Barrier"]\nshape = SubResource("Wall")'],
    Shader:['example.gdshader','shader_type canvas_item;\nvoid fragment() {\n COLOR = vec4(0.15 + 0.15 * cos(TIME + UV.x * 4.0), 0.2 + 0.65 * smoothstep(0.2, 0.8, UV.y + 0.2 * sin(UV.x * 7.0 + TIME)), 0.6 + 0.4 * cos(UV.x * 8.0 - TIME), 1.0);\n}'],
    Web:['example.html','<main><h1>Sound settings</h1><label>Effects <input type="range"></label><details><summary>More options</summary><label><input type="checkbox" checked> Spatial audio</label></details></main>']
  }

  // Inert parse only. Build a separate tree of local controls from a short
  // allowlist. No input nodes, attributes, styles or resource URLs are adopted.
  function page(source){
    const template=el('template'),root=el('div')
    template.innerHTML=source
    root.className='previewWeb'
    const supported=new Set('main article section div p h1 h2 h3 h4 h5 h6 ul ol li span strong em br label details summary select option progress meter fieldset legend input button a'.split(' '))
    const skip=new Set('head title script noscript iframe frame object embed template video audio canvas svg math style textarea'.split(' '))
    const ids=new Map(),links=[],targets=new Map()
    let count=0,controls=0
    function walk(node,parent,level){
      if(++count>2000||level>32)throw Error('Choose a smaller HTML page.')
      if(node.nodeType===3){parent.append(document.createTextNode(node.data));return}
      if(node.nodeType!==1||node.namespaceURI!=='http://www.w3.org/1999/xhtml'||skip.has(node.localName))return
      const tag=node.localName
      if(tag==='input'&&!['range','checkbox','radio'].includes(node.type))return
      const item=supported.has(tag)?el(tag==='a'?'button':tag):null
      if(item){
        if(node.id&&!ids.has(node.id))ids.set(node.id,item)
        item.hidden=node.hidden
        if(tag==='input'){
          item.type=node.type
          if(item.type==='range'){
            item.min=String(Math.max(-10000,Math.min(10000,Number(node.min)||0)))
            item.max=String(Math.max(Number(item.min),Math.min(10000,Number(node.max)||100)))
            item.value=node.value
          }else item.checked=node.hasAttribute('checked')
          if(item.type==='radio'&&node.name){
            const siblings=links.filter(l=>l.radio===node.name)
            links.push({radio:node.name,item})
            item.onchange=()=>{for(const l of links)if(l.radio===node.name&&l.item!==item)l.item.checked=false}
            if(item.checked)for(const l of siblings)l.item.checked=false
          }
        }
        if(item.localName==='button'){
          item.type='button'
          const fragment=node.getAttribute('href')||''
          if(tag==='a'&&fragment.startsWith('#'))links.push({item,jump:fragment.slice(1)})
          else if(tag==='button'&&node.hasAttribute('aria-controls'))links.push({item,toggle:node.getAttribute('aria-controls')})
          else item.disabled=true
        }
        if(tag==='details')item.open=node.hasAttribute('open')
        if(tag==='option')item.selected=node.hasAttribute('selected')
        if(tag==='progress'||tag==='meter'){
          item.max=Math.max(1,Math.min(10000,node.max))
          item.value=node.value
        }
        if('disabled' in item&&node.hasAttribute('disabled'))item.disabled=true
        if(['select','input','button','details'].includes(tag)&&++controls>128)throw Error('Choose at most 128 controls.')
        parent.append(item)
        targets.set(item,tag+' '+targets.size)
      }
      for(const child of node.childNodes)walk(child,item||parent,level+1)
    }
    for(const node of template.content.childNodes)walk(node,root,1)
    if(!targets.size)throw Error('No supported HTML elements.')
    for(const {item,jump,toggle} of links){
      if(!jump&&!toggle)continue
      const target=ids.get(jump||toggle)
      if(!target||target.contains(item)){item.disabled=true;continue}
      if(jump)item.onclick=()=>{root.scrollTop+=target.getBoundingClientRect().top-root.getBoundingClientRect().top}
      else{
        item.setAttribute('aria-expanded',String(!target.hidden))
        item.onclick=()=>{target.hidden=!target.hidden;item.setAttribute('aria-expanded',String(!target.hidden))}
      }
    }
    return {root,targets,description:'Rebuilt HTML · '+controls+' controls · Local behavior only'}
  }
  async function inspect(file){
    const match=/\.(tscn|gdshader|html?)$/i.exec(file.name)
    if(!match||!file.size||file.size>512*1024||file.name.length>240||/[/\\\x00-\x1f\u202a-\u202e\u2066-\u2069]/.test(file.name))
      throw Error('Choose .tscn, .gdshader or HTML files up to 512 KiB each.')
    const bytes=await file.arrayBuffer(),raw=new TextDecoder('utf8',{fatal:true}).decode(bytes)
    if(raw.includes('\0'))throw Error('Choose UTF-8 text.')
    const kind=match[1].toLowerCase()
    const view=kind==='gdshader'?studioEffects.shader(raw):kind==='tscn'?studioEffects.scene(raw):page(raw)
    const sha256=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),b=>b.toString(16).padStart(2,'0')).join('')
    return {...view,name:file.name,sha256}
  }
  function mount({annotate,notice,showReport}){
    const pair=$('previewPair'),play=$('previewPlay'),seek=$('previewSeek'),input=$('previewFiles')
    let cards=[],frame=0,request=0,last=0,loading=false
    let first=0,end=240
    const speed=$('previewSpeed'),loop=$('previewLoop')
    const keys=new Set()
    const dirty=()=>cards.some(c=>c.dirty())
    function pause(){
      cancelAnimationFrame(request)
      request=0
      keys.clear()
      play.textContent='Play'
    }
    function render(direction){
      seek.value=frame
      $('previewClock').textContent='Frame '+frame+' · '+(frame/24).toFixed(3)+' s'
      seek.setAttribute('aria-valuetext',$('previewClock').textContent)
      $('previewIn').disabled=frame>=end
      $('previewOut').disabled=frame<=first
      $('previewBack').disabled=frame===0
      $('previewNext').disabled=frame===240
      for(const card of cards){
        try{card.paint(frame,direction)}
        catch(error){pause();notice(error.message,true)}
      }
    }
    function tick(now){
      if(document.hidden||$('interactivePanel').hidden){pause();return}
      const interval=1000/(24*Number(speed.value))
      if(now-last>=interval){
        // Never skip an input sample or perform a burst of catch-up draws.
        last=now-(now-last)%interval
        const wrap=frame>=end
        frame=wrap?first:frame+1
        const dx=+keys.has('ArrowRight')-keys.has('ArrowLeft'),dy=+keys.has('ArrowDown')-keys.has('ArrowUp')
        render(!wrap&&(dx||dy)?[dx,dy]:null)
      }
      if(frame>=end&&!loop.checked)pause()
      else if(request)request=requestAnimationFrame(tick)
    }
    play.onclick=()=>{
      if(request){pause();return}
      if(frame<first||frame>=end){frame=first;render()}
      last=performance.now()
      request=requestAnimationFrame(tick)
      play.textContent='Pause'
    }
    function step(value){pause();frame=Math.min(240,Math.max(0,value));render()}
    function range(start,stop){
      pause()
      first=start
      end=stop
      $('previewBounds').textContent='Frames '+first+'–'+end
      $('previewFull').disabled=first===0&&end===240
      render()
    }
    $('previewIn').onclick=()=>range(frame,end)
    $('previewOut').onclick=()=>range(first,frame)
    $('previewFull').onclick=()=>range(0,240)
    speed.onchange=()=>{last=performance.now()}
    seek.oninput=()=>step(seek.valueAsNumber)
    $('previewBack').onclick=()=>step(frame-1)
    $('previewNext').onclick=()=>step(frame+1)
    $('previewReset').onclick=()=>{for(const card of cards)card.reset?.();step(0)}
    document.addEventListener('visibilitychange',()=>{if(document.hidden)pause()})
    window.addEventListener('pagehide',pause)
    window.addEventListener('blur',()=>keys.clear())
    function card(view,index){
      const box=el('article'),version=index?'B':'A'
      const title=el('h2',version+' · '+view.name),hint=el('p',view.sha256.slice(0,12)+' · '+view.description)
      const surface=el('div'),feedback=el('textarea'),where=el('p')
      const canvas=view.root?null:el('canvas')
      const ctx=canvas?.getContext('2d')
      const marker=el('span')
      marker.className='previewPin'
      marker.hidden=true
      surface.className='previewSurface'
      box.append(title,hint,surface)
      let anchor=null,position=null,marking=false,markedNode=null,linked=null
      function setMark(target,x,y,node){
        pause()
        const label=version+' · '+target
        anchor={name:view.name,sha256:view.sha256,target:label,x,y}
        if(canvas){anchor.frame=frame;anchor.time=frame/24}
        if(linked){
          anchor.reportSha256=linked.sha
          anchor.sceneSha256=view.sha256
        }
        where.textContent=label+(canvas?' · Frame '+frame:'')+' · '+Math.round(x*100)+'%, '+Math.round(y*100)+'%'
        if(markedNode)markedNode.classList.remove('previewChosen')
        markedNode=node
        if(node)node.classList.add('previewChosen')
        if(canvas){
          marker.style.left=x*100+'%'
          marker.style.top=y*100+'%'
          marker.hidden=false
        }
        clear.disabled=false
        save.disabled=false
      }
      function clearMark(){
        anchor=null
        marker.hidden=true
        if(markedNode)markedNode.classList.remove('previewChosen')
        markedNode=null
        where.textContent='No mark'
        save.disabled=clear.disabled=true
      }
      function pin(e,target,node){
        const r=node.getBoundingClientRect()
        const unit=n=>Math.max(0,Math.min(1,n))
        const x=e.detail&&r.width?unit((e.clientX-r.left)/r.width):.5
        const y=e.detail&&r.height?unit((e.clientY-r.top)/r.height):.5
        setMark(target,x,y,canvas?null:node)
      }
      const target=()=>view.rotate?'2D study '+view.width+'×'+view.height+(position?' · player '+position.join(', '):''):'Canvas fragment'
      if(canvas){
        canvas.width=view.width;canvas.height=view.height
        canvas.tabIndex=0
        canvas.setAttribute('aria-label','Version '+version+'. Click or press Enter to mark.'+
          (view.player?' Arrow keys move the character proxy.':''))
        canvas.onclick=e=>pin(e,target(),canvas)
        canvas.onkeydown=e=>{
          if(e.key==='Enter'){e.preventDefault();setMark(target(),.5,.5)}
          if(e.shiftKey&&['ArrowRight','ArrowLeft','ArrowDown','ArrowUp'].includes(e.key)){
            e.preventDefault()
            const x=(anchor?.x??.5)+({ArrowLeft:-1,ArrowRight:1}[e.key]||0)/100
            const y=(anchor?.y??.5)+({ArrowUp:-1,ArrowDown:1}[e.key]||0)/100
            setMark(target(),Math.max(0,Math.min(1,x)),Math.max(0,Math.min(1,y)))
            return
          }
          if(!view.player||!['ArrowRight','ArrowLeft','ArrowDown','ArrowUp'].includes(e.key))return
          e.preventDefault()
          if(request)keys.add(e.key)
          else if(frame<240){
            frame++
            render([{ArrowLeft:-1,ArrowRight:1}[e.key]||0,{ArrowUp:-1,ArrowDown:1}[e.key]||0])
          }
        }
        canvas.onkeyup=e=>keys.delete(e.key)
        canvas.onblur=()=>keys.clear()
        surface.append(canvas,marker)
        const help=view.player?'Arrow keys move the proxy by up to 5 px per step. Scrub to replay. ':''
        box.append(el('p',help+'Click to pin this frame. Enter pins the center. Shift + arrows move the pin.'))
        if(view.rotate){
          const choose=el('input'),message=el('p'),controls=el('div')
          controls.className='bar'
          choose.type='file';choose.accept='.json';choose.hidden=true
          const link=button('Link playtest',()=>choose.click())
          const inspect=button('Inspect run',()=>showReport(linked))
          inspect.hidden=true
          choose.onchange=async()=>{
            const file=choose.files[0]
            choose.value=''
            if(!file)return
            pause()
            link.disabled=true
            linked=null
            inspect.hidden=true
            message.textContent='Checking report…'
            try{
              const report=await sceneReview.parse(file)
              const run=report.info.playtest
              if(!run||run.sceneSha256!==view.sha256||report.info.validation?.ok!==(run.status==='passed'))throw Error()
              linked=report
              inspect.hidden=false
              message.textContent='Reported '+run.status+' · '+run.frames+' gameplay frames · Report '+report.sha.slice(0,12)+
                '. New marks include this reference. Preview frames are independent of the recorded run.'
            }catch{
              message.textContent='No link. Choose a valid playtest report for these exact scene bytes.'
            }finally{link.disabled=false}
          }
          const rotate=button('Portrait',()=>{
            pause()
            try{
              view={...view,...view.rotate()}
              canvas.width=view.width
              canvas.height=view.height
              surface.classList.toggle('portrait',view.width<view.height)
              rotate.textContent=view.width<view.height?'Landscape':'Portrait'
              hint.textContent=view.sha256.slice(0,12)+' · '+view.description
              render()
            }catch(error){notice(error.message,true)}
          })
          controls.append(rotate,link,inspect,choose)
          box.append(controls,message)
        }
      }else{
        const mark=button('Mark element',()=>{
          marking=!marking;mark.setAttribute('aria-pressed',String(marking))
          mark.textContent=marking?'Click an element…':'Mark element'
        })
        const narrow=button('Narrow layout',()=>{
          narrow.setAttribute('aria-pressed',String(view.root.classList.toggle('narrow')))
        })
        const controls=el('div')
        controls.className='bar'
        controls.append(mark,narrow)
        view.root.addEventListener('click',e=>{
          if(!marking||!view.targets.has(e.target))return
          e.preventDefault();e.stopPropagation()
          const item=e.target
          const state=item.type==='checkbox'||item.type==='radio'?(item.checked?' · off':' · on'):
            item.localName==='select'?' · option '+(item.selectedIndex+1):
            item.type==='range'?' · value '+item.value:''
          pin(e,'HTML '+view.targets.get(item)+state+' · '+view.root.clientWidth+' px wide',item)
          mark.click()
        },true)
        surface.append(view.root)
        box.append(controls)
      }
      feedback.rows=2
      feedback.onfocus=pause
      feedback.placeholder='What should change?'
      feedback.maxLength=1200
      feedback.setAttribute('aria-label','Version '+version+' feedback')
      const actions=el('div')
      actions.className='bar'
      const clear=button('Clear mark',clearMark)
      const save=button('Add to feedback',()=>{
        const text=feedback.value.trim()
        if(!text){feedback.focus();return}
        if(!anchor)return
        try{
          annotate({...anchor,text})
          feedback.value=''
          clearMark()
          notice('Added version '+version+' to Feedback.')
        }catch(error){notice(error.message,true)}
      })
      actions.append(save,clear)
      clearMark()
      box.append(where,feedback,actions)
      return {box,animated:!!canvas,reset:view.reset,player:view.player,dirty:()=>feedback.value.trim(),
        paint(index,direction){
          if(!canvas)return
          try{position=view.draw(ctx,index,direction)}
          catch(error){surface.hidden=true;throw error}
          surface.hidden=false
          marker.hidden=!anchor||index!==anchor.frame||anchor.target!==version+' · '+target()
        }}
    }
    async function open(files){
      if(loading){notice('Wait for the current preview to finish loading.',true);return}
      loading=true
      pause()
      try{
        if(!files.length||files.length>2)throw Error('Choose one file or a pair for side-by-side review.')
        const views=await Promise.all(files.map(inspect))
        if(views.length===2&&views[0].sha256===views[1].sha256)throw Error('Identical bytes. Choose two different versions.')
        const next=views.map(card)
        for(const item of next)item.paint(0)
        if(dirty()&&!confirm('Discard unfinished preview comments and open these files? Staged notes stay in Feedback.'))return
        pause()
        cards=next
        pair.replaceChildren(...cards.map(c=>c.box))
        $('previewTime').hidden=!cards.some(c=>c.animated)
        $('previewReset').hidden=!cards.some(c=>c.player)
        frame=0
        loop.checked=false
        speed.value='1'
        range(0,240)
        notice('Local study · No project code runs. Compare final visuals and behavior in the original editor.')
      }catch(error){notice(error.message,true)}
      finally{loading=false}
    }
    for(const [name,[file,source]] of Object.entries(samples))
      $('example'+name).onclick=()=>open([new File([source],file)])
    $('choosePreview').onclick=()=>input.click()
    input.onchange=()=>{const files=Array.from(input.files);input.value='';if(files.length)open(files)}
    return {open,pause,dirty}
  }
  return {mount,inspect}
})()

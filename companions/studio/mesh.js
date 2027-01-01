'use strict'
;(() => {
  const limit=120000
  function parse(text) {
    const points=[],triangles=[]
    const fail=message=>{throw Error(message)}
    let unknown=false
    // Parse geometry only. No libraries, texture paths or executable commands.
    for(const line of text.split(/\r?\n/)){
      const clean=line.split('#',1)[0].trim()
      if(!clean) continue
      if(clean.length>4096) fail('OBJ line exceeds 4096 characters.')
      const [op,...fields]=clean.split(/\s+/)
      if(op==='v'){
        if(points.length>=limit||fields.length<3) fail('Use up to 120,000 vertices with XYZ positions.')
        const position=fields.slice(0,3).map(Number)
        if(!position.every(n=>Number.isFinite(n)&&Math.abs(n)<=1e12)) fail('Invalid vertex.')
        points.push(position)
      }else if(op==='f'){
        if(fields.length!==3) fail('Export a triangulated OBJ for an accurate preview.')
        if(triangles.length>=limit) fail('Use a preview with up to 120,000 triangles.')
        triangles.push(fields.map(field=>{
          const a=field.split('/',1)[0]
          if(!/^-?[1-9]\d*$/.test(a)) fail('Invalid vertex reference.')
          const i=Number(a)
          const index=i<0?points.length+i:i-1
          if(index<0||index>=points.length) fail('Missing vertex.')
          return index
        }))
      }else if(!['o','g','mtllib','usemtl','vn','vt','s'].includes(op)) unknown=true
    }
    if(!triangles.length)fail('This file contains no triangles.')
    const min=[Infinity,Infinity,Infinity],max=[-Infinity,-Infinity,-Infinity]
    for(const point of points) point.forEach((v,i)=>{min[i]=Math.min(min[i],v);max[i]=Math.max(max[i],v)})
    const size=max.map((v,i)=>v-min[i])
    const span=Math.hypot(...size)
    if(!(span>1e-12))fail('Cannot fit a collapsed model.')
    const center=max.map((v,i)=>(v+min[i])/2)
    const data=new Float32Array(triangles.length*9)
    for(let f=0;f<triangles.length;f++)
      for(let corner=0;corner<3;corner++){
        const p=points[triangles[f][corner]]
        for(let i=0;i<3;i++) data[f*9+corner*3+i]=(p[i]-center[i])*1.8/span
      }
    return {data,size,vertices:points.length,triangles:triangles.length,unknown}
  }
  function viewport(canvas,onView=()=>{}) {
    const gl=canvas.getContext('webgl2',{alpha:false,antialias:true})
    if(!gl) throw Error('WebGL 2 is unavailable. Use the mesh in your editor.')
    const program=gl.createProgram()
    function shader(type,source) {
      const s=gl.createShader(type)
      gl.shaderSource(s,source)
      gl.compileShader(s)
      if(!gl.getShaderParameter(s,gl.COMPILE_STATUS)) throw Error('Could not initialize the 3D preview.')
      gl.attachShader(program,s)
      gl.deleteShader(s)
    }
    shader(gl.VERTEX_SHADER,`#version 300 es
      layout(location=0) in vec3 vertex;
      layout(location=1) in vec4 joint;
      layout(location=2) in vec4 weight;
      layout(location=3) in vec2 texcoord;
      layout(location=4) in vec4 vertexColor;
      out vec4 painted;
      out vec2 uv;
      uniform vec2 orbit;
      uniform vec2 fit;
      uniform mat4 world;
      uniform bool skinned;
      layout(std140) uniform Skin { mat4 bones[128]; };
      out vec3 v;
      out vec3 corner;
      void main(){
        float a=cos(orbit.x), b=sin(orbit.x), c=cos(orbit.y), d=sin(orbit.y);
        mat4 transform=world;
        if(skinned) {
          ivec4 j=ivec4(joint);
          transform=weight.x*bones[j.x]+weight.y*bones[j.y]+weight.z*bones[j.z]+weight.w*bones[j.w];
        }
        vec3 point=(transform*vec4(vertex,1.)).xyz;
        vec3 p=vec3(a*point.x+b*point.z,point.y,a*point.z-b*point.x);
        v=vec3(p.x,c*p.y-d*p.z,d*p.y+c*p.z);
        uv=texcoord;
        painted=vertexColor;
        corner=vec3(0.);
        corner[gl_VertexID%3]=1.;
        gl_Position=vec4(v.xy*fit,-v.z/16.,1.);
      }`)
    shader(gl.FRAGMENT_SHADER,`#version 300 es
      precision highp float;
      in vec3 v;
      in vec3 corner;
      in vec2 uv;
      in vec4 painted;
      uniform sampler2D albedo;
      uniform vec4 tint;
      uniform vec3 surface;
      uniform vec3 emission;
      uniform bool unlit;
      uniform bool blended;
      uniform bool edges;
      uniform float light;
      out vec4 color;
      void main(){
        vec3 n=normalize(cross(dFdx(v),dFdy(v)));
        float l=max(0.,dot(n,normalize(vec3(sin(light),0.8,cos(light)))));
        vec3 c=vec3(.42,.49,.60)*(.58+.9*l)+vec3(.14,.17,.22)*pow(1.-abs(n.z),2.);
        float opacity=1.;
        if(surface.x>=0.){
          vec4 base=tint*painted*texture(albedo,uv);
          if(base.a<surface.z)discard;
          if(blended)opacity=base.a;
          vec3 h=normalize(normalize(vec3(sin(light),.8,cos(light)))+vec3(0.,0.,1.));
          float gloss=1.-surface.y;
          vec3 spec=mix(vec3(.04),base.rgb,surface.x)*pow(max(0.,dot(n,h)),4.+100.*gloss*gloss);
          vec3 linear=unlit?base.rgb:base.rgb*(.31+.69*l)+spec*(.1+.9*gloss)+emission;
          c=mix(12.92*linear,1.055*pow(linear,vec3(1./2.4))-.055,step(vec3(.0031308),linear));
        }
        vec3 k=smoothstep(vec3(0.),1.3*fwidth(corner),corner);
        if(edges)c=mix(vec3(.09,.11,.14),c,min(min(k.x,k.y),k.z));
        color=vec4(c,opacity);
      }`)
    gl.linkProgram(program)
    if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error('Preview program unavailable.')
    const uniform=name=>gl.getUniformLocation(program,name)
    const u={fit:uniform('fit'),orbit:uniform('orbit'),edges:uniform('edges'),light:uniform('light')}
    gl.useProgram(program)
    gl.clearColor(.095,.102,.122,1)
    gl.enable(gl.DEPTH_TEST)
    const buffers=Array.from({length:5},()=>gl.createBuffer())
    const emission=uniform('emission'),unlit=uniform('unlit'),blended=uniform('blended')
    const tint=uniform('tint'),surface=uniform('surface')
    const white=gl.createTexture()
    gl.bindTexture(gl.TEXTURE_2D,white)
    gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,1,1,0,gl.RGBA,gl.UNSIGNED_BYTE,new Uint8Array([255,255,255,255]))
    let textures=[], materials=true
    function upload(model,images){
      const next=[]
      try{
        images.forEach((image,i)=>{
          const tex=gl.createTexture(),{wrapS,wrapT,nearest}=model.textures[i]
          if(!tex)throw Error('Texture memory unavailable.')
          next.push(tex)
          gl.bindTexture(gl.TEXTURE_2D,tex)
          gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_WRAP_S,wrapS)
          gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_WRAP_T,wrapT)
          gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MAG_FILTER,nearest?gl.NEAREST:gl.LINEAR)
          gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MIN_FILTER,nearest?gl.NEAREST_MIPMAP_NEAREST:gl.LINEAR_MIPMAP_LINEAR)
          gl.texImage2D(gl.TEXTURE_2D,0,gl.SRGB8_ALPHA8,gl.RGBA,gl.UNSIGNED_BYTE,image)
          gl.generateMipmap(gl.TEXTURE_2D)
          if(gl.getError()!==gl.NO_ERROR)throw Error('Embedded texture unavailable on this graphics device.')
        })
      }catch(e){
        next.forEach(texture=>gl.deleteTexture(texture))
        throw e
      }
      textures.forEach(texture=>gl.deleteTexture(texture))
      textures=next
    }
    function attribute(index,data,type,components) {
      gl.bindBuffer(gl.ARRAY_BUFFER,buffers[index])
      gl.bufferData(gl.ARRAY_BUFFER,data||0,gl.STATIC_DRAW)
      if(!data){gl.disableVertexAttribArray(index);return}
      gl.enableVertexAttribArray(index)
      gl.vertexAttribPointer(index,components,type,false,0,0)
    }
    const skinned=uniform('skinned')
    const palette=gl.createBuffer()
    gl.uniformBlockBinding(program,gl.getUniformBlockIndex(program,'Skin'),0)
    gl.bindBufferBase(gl.UNIFORM_BUFFER,0,palette)
    gl.bufferData(gl.UNIFORM_BUFFER,128*16*4,gl.DYNAMIC_DRAW)
    const world=uniform('world')
    const identity=new Float32Array([1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1])
    let draws=[], request=0, yaw,pitch,zoom,light,edges=false
    function pose(){return {yaw,pitch,zoom,light,edges}}
    function mirrored(m){
      return m[0]*(m[5]*m[10]-m[6]*m[9])-m[4]*(m[1]*m[10]-m[2]*m[9])+m[8]*(m[1]*m[6]-m[2]*m[5])<0
    }
    function renderBatch(batch){
      const m=materials&&batch.material
      gl.bindTexture(gl.TEXTURE_2D,m&&textures[m.slot]||white)
      if(m){
        gl.uniform4fv(tint,m.tint)
        gl.uniform3f(surface,m.metallic,m.roughness,m.cutoff)
        gl.uniform3fv(emission,m.emission)
        gl.uniform1i(unlit,m.unlit?1:0)
        gl.uniform1i(blended,m.blend?1:0)
      }else gl.uniform3f(surface,-1,0,0)
      if(!m || (m.doubleSided&&!m.blend))gl.disable(gl.CULL_FACE)
      else{
        gl.enable(gl.CULL_FACE)
        if(m.doubleSided){
          // Render the rear surface of a translucent shell before its front.
          gl.cullFace(gl.FRONT)
          gl.drawArrays(gl.TRIANGLES,batch.first,batch.count)
        }
        gl.cullFace(gl.BACK)
      }
      gl.drawArrays(gl.TRIANGLES,batch.first,batch.count)
    }
    function transform(part){
      gl.uniform1i(skinned,part.palette?1:0)
      if(part.palette) gl.bufferSubData(gl.UNIFORM_BUFFER,0,part.palette)
      else gl.uniformMatrix4fv(world,false,part.matrix)
      gl.frontFace(!part.palette&&mirrored(part.matrix)?gl.CW:gl.CCW)
    }
    function draw(){
      request=0
      if(document.hidden||!canvas.clientWidth||!canvas.clientHeight)return
      const scale=Math.min(devicePixelRatio||1,2,1900/canvas.clientWidth,1400/canvas.clientHeight)
      const w=Math.round(canvas.clientWidth*scale),h=Math.round(canvas.clientHeight*scale)
      if(canvas.width!==w)canvas.width=w
      if(canvas.height!==h)canvas.height=h
      gl.viewport(0,0,w,h)
      gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT)
      gl.uniform2f(u.orbit,yaw,pitch)
      gl.uniform1i(u.edges,edges?1:0)
      gl.uniform1f(u.light,light)
      gl.uniform2f(u.fit,zoom*Math.min(w,h)/w,zoom*Math.min(w,h)/h)
      const transparent=[]
      let active
      for(const part of draws) {
        if(part.positions){
          gl.bindBuffer(gl.ARRAY_BUFFER,buffers[0])
          gl.bufferSubData(gl.ARRAY_BUFFER,part.first*3*4,part.positions)
          part.positions=null
        }
        for(const batch of part.batches??[part]) {
          if(materials&&batch.material?.blend){
            const [x,y,z]=batch.center
            const depth=Math.sin(pitch)*y+Math.cos(pitch)*(Math.cos(yaw)*z-Math.sin(yaw)*x)
            transparent.push({part,batch,depth})
          }else{
            if(active!==part){transform(part);active=part}
            renderBatch(batch)
          }
        }
      }
      if(transparent.length){
        // Opaque and cutout geometry already populated the depth buffer.
        // Blend far-to-near without obscuring subsequent transparent layers.
        gl.enable(gl.BLEND)
        gl.blendFunc(gl.SRC_ALPHA,gl.ONE_MINUS_SRC_ALPHA)
        gl.depthMask(false)
        for(const {part,batch} of transparent.sort((a,b)=>a.depth-b.depth)){
          if(active!==part){transform(part);active=part}
          renderBatch(batch)
        }
        gl.depthMask(true)
        gl.disable(gl.BLEND)
      }
      gl.disable(gl.CULL_FACE)
    }
    function repaint(){if(!request&&!document.hidden)request=requestAnimationFrame(draw)}
    function changed(){repaint();onView(pose())}
    function reset(){yaw=-.55;pitch=.38;zoom=1;light=-.65;changed()}
    function move(dx,dy,scale=1){
      yaw+=dx
      pitch=Math.min(Math.PI/2,Math.max(-Math.PI/2,pitch+dy))
      zoom=Math.max(.3,Math.min(6,zoom*scale))
      changed()
    }
    canvas.onpointerdown=e=>{canvas.setPointerCapture(e.pointerId);canvas.focus()}
    canvas.onpointermove=e=>{if(canvas.hasPointerCapture(e.pointerId)) move(.009*e.movementX,.009*e.movementY)}
    canvas.onkeydown=e=>{
      const ops={ArrowLeft:[-.12,0],ArrowRight:[.12,0],ArrowUp:[0,-.12],ArrowDown:[0,.12],'+':[0,0,1.15],'=':[0,0,1.15],'-':[0,0,1/1.15]}
      if(e.altKey||e.metaKey||e.ctrlKey)return
      if(Object.hasOwn(ops,e.key)){e.preventDefault();move(...ops[e.key])}
      if(e.key==='Home'){e.preventDefault();reset()}
    }
    new ResizeObserver(repaint).observe(canvas)
    document.addEventListener('visibilitychange',()=>{
      if(document.hidden){cancelAnimationFrame(request);request=0}
      else repaint()
    })
    return {pose,move,reset,repaint,
      sync(p){yaw=p.yaw;pitch=p.pitch;zoom=p.zoom;light=p.light;edges=p.edges;repaint()},
      edges(value){edges=value;changed()},
      light(value){light=value;changed()},
      materials(value){materials=value;repaint()},
      set(model,images=[]){
        upload(model,images)
        attribute(0,model?.data,gl.FLOAT,3)
        attribute(1,model?.indices,gl.UNSIGNED_BYTE,4)
        attribute(2,model?.weights,gl.FLOAT,4)
        attribute(3,model?.uv,gl.FLOAT,2)
        attribute(4,model?.colors,gl.FLOAT,4)
        if(!model?.colors)gl.vertexAttrib4f(4,1,1,1,1)
        draws=model?.draws ?? [{first:0,count:model?.triangles*3||0,matrix:identity}]
        if(gl.getError()!==gl.NO_ERROR)throw Error('The graphics device could not load this mesh.')
        reset()
      }}
  }
  globalThis.meshPreview={parse,viewport}
})()

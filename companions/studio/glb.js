'use strict'
// A local geometry reader for uncompressed triangles and transform animation.
// Nothing in the document is resolved as a path, URL, shader or script.
;(() => {
  function check(ok, message='Invalid GLB data or unsupported layout.') {
    if (!ok) throw Error(message)
  }
  const integer = n => Number.isSafeInteger(n) && n >= 0
  function list(items, limit) {
    check(Array.isArray(items) && items.length <= limit)
    return items
  }
  function at(items, i) {
    check(integer(i) && i < items.length && items[i] && typeof items[i] === 'object')
    return items[i]
  }
  // Bound raster size before decoding. Never give the browser a URL from a model.
  function dimensions(bytes,mime) {
    const view=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength)
    const fail='Invalid or unsupported embedded PNG/JPEG texture.'
    check(bytes.length>=32,fail)
    if(mime==='image/png'){
      check(view.getUint32(0)===0x89504e47 && view.getUint32(4)===0x0d0a1a0a &&
        view.getUint32(8)===13 && view.getUint32(12)===0x49484452,fail)
      for(let offset=8;offset+12<=bytes.length;){
        const type=view.getUint32(offset+4)
        check(type!==0x6163544c, 'Animated PNG textures are unsupported.')
        const end=offset+12+view.getUint32(offset)
        check(end<=bytes.length,fail)
        if(type===0x49454e44)return [view.getUint32(16),view.getUint32(20)]
        offset=end
      }
    }else if(mime==='image/jpeg' && view.getUint16(0)===0xffd8){
      let pos=2
      while(pos+9<bytes.length && bytes[pos++]===255) {
        while(bytes[pos]===255)pos++
        check(pos+8<bytes.length,fail)
        const marker=bytes[pos++], length=view.getUint16(pos)
        check(length>=2 && pos+length<=bytes.length,fail)
        if([192,193,194].includes(marker)){
          check(length>=8,fail)
          return [view.getUint16(pos+5),view.getUint16(pos+3)]
        }
        check(marker!==218 && marker!==217,fail)
        pos+=length
      }
    }
    throw Error(fail)
  }
  function materials(doc,bytes,views,base,size) {
    const textures=[], used=new Map(), images=new Map()
    let pixels=0, total=0
    function texture(id) {
      if(images.has(id))return images.get(id)
      const tex=at(list(doc.textures,256),id)
      const image=at(doc.images??[],tex.source)
      const view=at(views,image.bufferView)
      const start=view.byteOffset??0,length=view.byteLength
      check(view.buffer===0 && integer(start) && integer(length) && start+length<=size &&
        !view.extensions && !view.byteStride,'Invalid embedded image range.')
      total+=length
      check(textures.length<16 && total<=8*1024*1024,'Use up to 16 base color textures totaling 8 MiB.')
      const data=new Uint8Array(bytes,base+start,length)
      const [width,height]=dimensions(data,image.mimeType)
      pixels+=width*height
      check(width && height && width<=4096 && height<=4096 && pixels<=8388608,
        'Use textures up to 4,096 pixels per edge and 8 megapixels in total.')
      const sampler=tex.sampler===undefined?{}:at(list(doc.samplers,256),tex.sampler)
      const wrapS=sampler.wrapS??10497, wrapT=sampler.wrapT??10497
      check([wrapS,wrapT].every(v=>[33071,33648,10497].includes(v)))
      const index=textures.length
      textures.push({data,mime:image.mimeType,width,height,wrapS,wrapT,nearest:sampler.magFilter===9728})
      images.set(id,index)
      return index
    }
    function get(id){
      if(used.has(id))return used.get(id)
      const source=id===undefined?{}:at(list(doc.materials,512),id)
      const pbr=source.pbrMetallicRoughness??{}
      const tint=pbr.baseColorFactor??[1,1,1,1]
      const metallic=pbr.metallicFactor??1, roughness=pbr.roughnessFactor??1
      const unit=v=>Number.isFinite(v)&&v>=0&&v<=1
      check(Array.isArray(tint)&&tint.length===4&&tint.every(unit)&&unit(metallic)&&unit(roughness),
        'Invalid material factors.')
      const alpha=source.alphaMode??'OPAQUE',cutoff=source.alphaCutoff??.5
      check(['MASK','BLEND','OPAQUE'].includes(alpha)&&Number.isFinite(cutoff)&&cutoff>=0)
      const doubleSided=source.doubleSided??false
      const emission=source.emissiveFactor??[0,0,0]
      const unlit=source.extensions?.KHR_materials_unlit!==undefined
      const strength=source.extensions?.KHR_materials_emissive_strength?.emissiveStrength??1
      check(typeof doubleSided==='boolean' && Array.isArray(emission)&&emission.length===3&&emission.every(unit) &&
        Number.isFinite(strength)&&strength>=0&&strength<=1e6,'Invalid GLB face or emission settings.')
      const material={tint,metallic,roughness,doubleSided,unlit,alpha,cutoff:alpha==='MASK'?cutoff:-1,
        emission:emission.map(v=>v*strength),blend:alpha==='BLEND',
        name:typeof source.name==='string'?source.name.slice(0,100):id===undefined?'Default material':'Material '+(id+1)}
      material.omitted=[
        source.normalTexture&&'normal map',source.occlusionTexture&&'occlusion map',
        source.emissiveTexture&&'emissive map',pbr.metallicRoughnessTexture&&'metallic/roughness map',
        ...Object.keys(source.extensions??{}).filter(key=>!['KHR_materials_unlit','KHR_materials_emissive_strength'].includes(key))
      ].filter(Boolean)
      const tex=pbr.baseColorTexture
      if(tex) {
        check(!tex.extensions?.KHR_texture_transform,'Bake the texture transform into the UVs for this preview.')
        material.slot=texture(tex.index)
        material.uv=tex.texCoord??0
        check(integer(material.uv)&&material.uv<=7,'Unsupported UV set.')
      }
      used.set(id,material)
      return material
    }
    return {textures,get,used}
  }
  async function decodeTextures(model) {
    const images=[]
    try {
      for(const {data,mime,width,height} of model.textures??[]) {
        const image=await createImageBitmap(new Blob([data],{type:mime}),
          {premultiplyAlpha:'none',colorSpaceConversion:'none'})
        images.push(image)
        check(image.width===width && image.height===height)
      }
      return images
    }catch{
      for(const image of images)image.close()
      throw Error('Could not decode a bounded embedded PNG or JPEG. Check the GLB export.')
    }
  }
  function unpack(bytes) {
    check(bytes.byteLength >= 28 && bytes.byteLength <= 12*1024*1024)
    const header = new DataView(bytes)
    const u32 = offset => header.getUint32(offset,true)
    check(u32(0) === 0x46546c67 && u32(4) === 2 && u32(8) === bytes.byteLength,
      'Choose a complete binary glTF 2.0 file (.glb).')
    const jsonLength = u32(12), bin = 20+jsonLength
    check(jsonLength <= 2*1024*1024 && jsonLength%4 === 0 && u32(16) === 0x4e4f534a)
    check(bin+8 <= bytes.byteLength && u32(bin+4) === 0x004e4942 &&
      u32(bin)%4 === 0 && bin+8+u32(bin) === bytes.byteLength)
    let doc
    try {
      doc = JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(new Uint8Array(bytes,20,jsonLength)))
    } catch {throw Error('Unreadable GLB description.')}
    check(doc?.asset?.version === '2.0' && (!doc.asset.minVersion || doc.asset.minVersion === '2.0'))
    check(list(doc.extensionsRequired ?? [],128).every(x=>['KHR_materials_unlit','KHR_materials_emissive_strength'].includes(x)) &&
      !list(doc.extensionsUsed ?? [],128).some(x=>['EXT_mesh_gpu_instancing','EXT_meshopt_compression','KHR_draco_mesh_compression'].includes(x)),
      'This preview cannot read a required extension, GPU instancing or compressed geometry.')
    const buffer = at(list(doc.buffers,1),0)
    check(buffer.uri === undefined && list(doc.images ?? [],2048).every(i=>i && i.uri === undefined),
      'Use a self-contained GLB without external files or data URIs.')
    const size = buffer.byteLength
    check(integer(size) && size <= u32(bin) && size+3 >= u32(bin))
    return {doc, base:bin+8, size}
  }

  // Column-major affine matrices, also used as WebGL uniforms.
  function multiply(a,b) {
    const c = new Float64Array(16)
    for(let i=0;i<16;i+=4) for(let j=0;j<3;j++)
      c[i+j] = a[j]*b[i]+a[4+j]*b[i+1]+a[8+j]*b[i+2]+(i===12?a[12+j]:0)
    c[15]=1
    return c
  }
  const zero=[0,0,0], unit=[1,1,1], identity=[0,0,0,1]
  function trs({translation:t,rotation:[x,y,z,w],scale:s}) {
    const k=2/(x*x+y*y+z*z+w*w)
    return [
      s[0]*(1-k*(y*y+z*z)),s[0]*k*(x*y+w*z),s[0]*k*(x*z-w*y),0,
      s[1]*k*(x*y-w*z),s[1]*(1-k*(x*x+z*z)),s[1]*k*(y*z+w*x),0,
      s[2]*k*(x*z+w*y),s[2]*k*(y*z-w*x),s[2]*(1-k*(x*x+y*y)),0,
      ...t,1
    ]
  }
  function sample({path, times, values, step, tangents}, time) {
    let low=0, high=times.length
    while(low+1<high) {
      const mid=(low+high)>>1
      if(time<times[mid])high=mid
      else low=mid
    }
    const a=values[low], b=values[high]
    if(step || !b || time<=times[low])return a
    const dt=times[high]-times[low], f=(time-times[low])/dt
    if(tangents) {
      // Derivatives are per second. A quaternion curve follows the author's
      // signed components, without the sign flip used for spherical interpolation.
      const out=tangents[low].out, into=tangents[high].into
      const blend=f*f*(3-2*f)
      const v=a.map((x,i)=>x*(1-blend)+b[i]*blend+dt*f*(1-f)*((1-f)*out[i]-f*into[i]))
      check(v.every(x=>Number.isFinite(x) && Math.abs(x)<=1e12),'Curve exceeds preview range.')
      if(path!=='rotation')return v
      const length=Math.hypot(...v)
      check(length>1e-8,'Invalid rotation on GLB curve.')
      return v.map(x=>x/length)
    }
    let left=1-f, right=f
    if(path==='rotation') {
      // glTF rotation uses shortest-path spherical interpolation.
      const dot=a.reduce((s,v,i)=>s+v*b[i],0)
      if(Math.abs(dot)<.9995) {
        const angle=Math.acos(Math.abs(dot))
        left=Math.sin(left*angle)/Math.sin(angle)
        right=Math.sin(right*angle)/Math.sin(angle)
      }
      if(dot<0)right=-right
    }
    return a.map((v,i)=>v*left+b[i]*right)
  }
  function parse(bytes) {
    const {doc,base,size}=unpack(bytes)
    const views=list(doc.bufferViews,8192), accessors=list(doc.accessors,8192)
    const surface=materials(doc,bytes,views,base,size)
    const meshes=list(doc.meshes,1024), nodes=list(doc.nodes,1024)
    const scene=at(list(doc.scenes,128),doc.scene ?? 0)
    const draws=[], ordered=[], byId=new Map()
    let vertices=0, triangles=0, keys=0, channels=0, jointCount=0

    function reader(id,type,limit,kind='float') {
      const acc=at(accessors,id), view=at(views,acc.bufferView)
      check(!acc.sparse && view.buffer===0 && !view.extensions?.EXT_meshopt_compression,
        'Sparse or compressed geometry is unsupported.')
      check(acc.type===type && integer(acc.count) && acc.count>0 && acc.count<=limit,
        'Invalid geometry or animation size. Use a smaller preview.')
      const component=acc.componentType
      const allowed={index:[5121,5123,5125],float:[5126],weights:[5121,5123,5126],uv:[5121,5123,5126],color:[5121,5123,5126],joints:[5121,5123]}
      check(allowed[kind].includes(component))
      const normalized=['weights','uv','color'].includes(kind)&&component!==5126
      check((acc.normalized??false)===normalized,'Integer weights, colors and UVs must be normalized.')
      const width=component===5121?1:component===5123?2:4
      const item=width*({SCALAR:1,VEC2:2,VEC3:3,VEC4:4,MAT4:16}[type])
      const start=view.byteOffset ?? 0, offset=acc.byteOffset ?? 0, stride=view.byteStride ?? item
      check(integer(start) && integer(offset) && integer(view.byteLength) && start+view.byteLength<=size)
      check(integer(stride) && stride>=item && stride<=252 && stride%width===0 &&
        offset%width===0 && start%width===0 && offset+(acc.count-1)*stride+item<=view.byteLength)
      const data=new DataView(bytes,base+start+offset,view.byteLength-offset)
      const read=component===5121?'getUint8':component===5123?'getUint16':component===5125?'getUint32':'getFloat32'
      const divisor=normalized?(width===1?255:65535):1
      return {count:acc.count, get:(i,j=0)=>data[read](i*stride+j*width,true)/divisor}
    }
    function vector(a,n,rotation=n===4) {
      check(Array.isArray(a) && a.length===n && a.every(v=>Number.isFinite(v) && Math.abs(v)<=1e12))
      if(rotation) {
        const norm=Math.hypot(...a)
        check(Math.abs(norm-1)<.001,'Invalid rotation in GLB.')
        return a.map(v=>v/norm)
      }
      return a
    }
    let primitives=0,hasColors=false,morphPoints=0
    function visit(id,parent,depth) {
      const node=at(nodes,id)
      check(depth<=64 && !byId.has(id),'Invalid or overly deep GLB hierarchy.')
      check(!node.extensions?.EXT_mesh_gpu_instancing,'GPU instances require the original editor.')
      check(node.weights===undefined || node.mesh!==undefined)
      check(node.skin===undefined || node.mesh!==undefined)
      const item={parent,translation:vector(node.translation ?? zero,3),
        rotation:vector(node.rotation ?? identity,4), scale:vector(node.scale ?? unit,3)}
      if(node.matrix!==undefined) {
        const m=vector(node.matrix,16)
        check(!node.translation && !node.rotation && !node.scale && !m[3] && !m[7] && !m[11] && m[15]===1)
        item.matrix=m
      }
      byId.set(id,item)
      ordered.push(item)
      if(node.mesh!==undefined) {
        const first=triangles*3, parts=[], batches=[]
        const mesh=at(meshes,node.mesh)
        for(const p of list(mesh.primitives,1024)) {
          check((p?.mode ?? 4)===4 && !p?.extensions?.KHR_draco_mesh_compression,
            'Use uncompressed GLB triangles.')
          const xyz=reader(p.attributes?.POSITION,'VEC3',120000-vertices)
          const index=p.indices===undefined?null:reader(p.indices,'SCALAR',360000-triangles*3,'index')
          const count=index?.count ?? xyz.count
          check(count%3===0)
          const targets=list(p.targets??[],16)
          if(parts.length)check(targets.length===parts[0].deltas.length,'Inconsistent morph target count.')
          morphPoints+=count*targets.length
          check(morphPoints<=480000,'Use fewer morph targets or a smaller preview mesh.')
          const deltas=targets.map(target=>{
            check(Object.keys(target).every(k=>['POSITION','NORMAL','TANGENT'].includes(k)),
              'Use position morphs. Animated colors or UVs require the original editor.')
            const delta=reader(target.POSITION,'VEC3',xyz.count)
            check(delta.count===xyz.count,'Morph position count differs from its mesh.')
            return delta
          })
          check(++primitives<=2048,'Too many mesh parts for interactive preview.')
          const material=surface.get(p.material)
          let uv
          if(material?.slot!==undefined) {
            uv=reader(p.attributes['TEXCOORD_'+material.uv],'VEC2',xyz.count,'uv')
            check(uv.count===xyz.count)
          }
          let color,channels
          const colorIndex=p.attributes.COLOR_0
          if(colorIndex!==undefined){
            const type=at(accessors,colorIndex).type
            check(type==='VEC3'||type==='VEC4','Vertex colors need RGB or RGBA components.')
            color=reader(colorIndex,type,xyz.count,'color')
            check(color.count===xyz.count)
            channels=type==='VEC4'?4:3
            hasColors=true
          }
          const batch={first:triangles*3,count,material}
          if(material.blend)batch.center=[0,0,0]
          batches.push(batch)
          let joints,weights
          if(node.skin!==undefined){
            check(!Object.keys(p.attributes).some(k=>/^(JOINTS|WEIGHTS)_/.test(k)&&!k.endsWith('_0')),
              'Export at most four joint influences per vertex.')
            joints=reader(p.attributes.JOINTS_0,'VEC4',xyz.count,'joints')
            weights=reader(p.attributes.WEIGHTS_0,'VEC4',xyz.count,'weights')
            check(joints.count===xyz.count&&weights.count===xyz.count)
          }
          vertices+=xyz.count
          triangles+=count/3
          parts.push({xyz,index,count,joints,weights,uv,color,channels,batch,deltas})
        }
        check(parts.length>0)
        const width=parts[0].deltas.length
        if(!width)check(node.weights===undefined && mesh.weights===undefined)
        else {
          const defaults=vector(mesh.weights??Array(width).fill(0),width,false)
          item.weights=vector(node.weights??defaults,width,false)
        }
        draws.push({item,parts,batches,skin:node.skin,first,count:triangles*3-first,matrix:new Float32Array(16)})
      }
      for(const child of list(node.children ?? [],1024)) visit(child,item,depth+1)
    }
    for(const root of list(scene.nodes,1024)) visit(root,null,0)
    check(triangles>0,'No triangles in the selected GLB scene.')
    const data=new Float32Array(triangles*9)
    const uv=surface.textures.length?new Float32Array(triangles*6):null
    const colors=hasColors?new Float32Array(triangles*12).fill(1):null
    const skinned=draws.some(d=>d.skin!==undefined)
    const indices=skinned?new Uint8Array(triangles*12):null
    const weights=skinned?new Float32Array(triangles*12):null
    const bounds=[]
    // Resolve after walking the scene because joints may follow their mesh.
    function bind(draw) {
      const skin=at(list(doc.skins,128),draw.skin)
      const ids=list(skin.joints,128)
      jointCount+=ids.length
      check(ids.length && new Set(ids).size===ids.length && jointCount<=1024,
        'Use distinct joints and at most 1,024 joint references across meshes.')
      const inverse=skin.inverseBindMatrices===undefined?null:reader(skin.inverseBindMatrices,'MAT4',128)
      check(!inverse||inverse.count===ids.length)
      draw.palette=new Float32Array(ids.length*16)
      draw.bones=ids.map((id,i)=>{
        const item=byId.get(id)
        check(item,'Missing skin joint in the active scene.')
        const bind=inverse?vector(Array.from({length:16},(_,k)=>inverse.get(i,k)),16):null
        check(!bind||(!bind[3]&&!bind[7]&&!bind[11]&&bind[15]===1),'Invalid inverse bind matrix.')
        return {item,bind,min:[Infinity,Infinity,Infinity],max:[-Infinity,-Infinity,-Infinity]}
      })
    }
    function influence(draw,part,point,vertex) {
      const start=vertex*4
      let sum=0
      for(let j=0;j<4;j++) {
        const id=part.joints.get(point,j), weight=part.weights.get(point,j)
        check(id<draw.bones.length && weight>=0 && weight<=1,'Invalid skin joint or weight.')
        indices[start+j]=id
        weights[start+j]=weight
        sum+=weight
        if(!weight)continue
        const bone=draw.bones[id]
        for(let k=0;k<3;k++) {
          const n=data[vertex*3+k]
          bone.min[k]=Math.min(bone.min[k],n)
          bone.max[k]=Math.max(bone.max[k],n)
        }
      }
      check(Math.abs(1-sum)<.01,'Skin weights must sum to one.')
      for(let j=0;j<4;j++)weights[start+j]/=sum
    }
    for(const draw of draws) {
      if(draw.skin!==undefined)bind(draw)
      let offset=draw.first*3
      const min=[Infinity,Infinity,Infinity], max=[-Infinity,-Infinity,-Infinity]
      if(draw.item.weights)draw.targets=draw.item.weights.map(()=>({
        delta:new Float32Array(draw.count*3), min:[Infinity,Infinity,Infinity], max:[-Infinity,-Infinity,-Infinity]
      }))
      for(const part of draw.parts) for(let i=0;i<part.count;i++) {
        const {xyz,index}=part
        const point=index?index.get(i):i
        check(point<xyz.count,'Invalid GLB index.')
        for(let j=0;j<3;j++) {
          const x=xyz.get(point,j)
          check(Number.isFinite(x) && Math.abs(x)<=1e12,'Invalid GLB position.')
          min[j]=Math.min(min[j],x)
          max[j]=Math.max(max[j],x)
          for(let i=0;i<part.deltas.length;i++){
            const d=part.deltas[i].get(point,j), target=draw.targets[i]
            check(Number.isFinite(d)&&Math.abs(d)<=1e12,'Invalid morph delta.')
            target.delta[offset-draw.first*3]=d
            target.min[j]=Math.min(target.min[j],d)
            target.max[j]=Math.max(target.max[j],d)
          }
          data[offset++]=x
        }
        if(draw.bones)influence(draw,part,point,offset/3-1)
        if(part.color)for(let k=0;k<part.channels;k++) {
          const n=part.color.get(point,k)
          check(Number.isFinite(n)&&n>=0&&n<=1,'Invalid GLB vertex color.')
          colors[(offset/3-1)*4+k]=n
        }
        if(part.uv)for(let k=0;k<2;k++) {
          const n=part.uv.get(point,k)
          check(Number.isFinite(n)&&Math.abs(n)<=1e6,'Invalid GLB texture coordinates.')
          uv[(offset/3-1)*2+k]=n
        }
      }
      draw.min=min
      draw.max=max
      if(draw.targets){
        draw.base=data.slice(draw.first*3,offset)
        if(draw.bones)for(const bone of draw.bones)bone.morph={item:draw.item,targets:draw.targets}
      }
      // Positive weights keep every blended vertex inside the union's box.
      if(draw.bones)bounds.push(...draw.bones.filter(b=>Number.isFinite(b.min[0])))
      else bounds.push(draw)
      delete draw.parts
    }
    const clips=list(doc.animations ?? [],64).map((animation,i)=>{
      const samplers=list(animation.samplers,512)
      const seen=new Set()
      let duration=0
      const tracks=list(animation.channels,512).map(channel=>{
        const {node,path}=channel.target ?? {}
        const item=byId.get(node), key=node+'-'+path
        const morph=path==='weights'
        check(item && !item.matrix && (morph?item.weights:['translation','rotation','scale'].includes(path)) && !seen.has(key),
          'Use distinct transform or morph tracks on nodes in the active scene.')
        seen.add(key)
        const sampler=at(samplers,channel.sampler)
        const mode=sampler.interpolation ?? 'LINEAR'
        check(['STEP','LINEAR','CUBICSPLINE'].includes(mode),'Unsupported GLB animation interpolation.')
        const input=reader(sampler.input,'SCALAR',120000-keys)
        keys+=input.count*(morph?item.weights.length:1)
        check(keys<=120000,'Too many animation keys.')
        check(++channels<=2048,'Too many animation tracks.')
        const n=morph?item.weights.length:path==='rotation'?4:3
        const cubic=mode==='CUBICSPLINE'
        const count=input.count*(cubic?3:1)*(morph?n:1)
        const output=reader(sampler.output,morph?'SCALAR':'VEC'+n,count)
        check(output.count===count && (!cubic || input.count>=2),'Invalid animation sample count.')
        const times=[],values=[]
        const tangents=cubic?[]:null
        const read=index=>Array.from({length:n},(_,k)=>morph?output.get(index*n+k):output.get(index,k))
        for(let j=0;j<input.count;j++) {
          const t=input.get(j)
          check(t>=0 && t<=86400 && (!j || t>times[j-1]),'Invalid GLB keyframe time.')
          times.push(t)
          values.push(vector(read(cubic?3*j+1:j),n,path==='rotation'))
          if(cubic) {
            const into=read(3*j), out=read(3*j+2)
            check([...into,...out].every(v=>Number.isFinite(v)&&Math.abs(v)<=1e12),'Invalid GLB tangent.')
            tangents.push({into,out})
          }
        }
        duration=Math.max(duration,times.at(-1))
        return {item,path,times,values,tangents,step:mode==='STEP'}
      })
      check(tracks.length>0)
      const name=typeof animation.name==='string'?animation.name.slice(0,128).replace(/[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/g,' ').trim():''
      return {label:'Clip '+(i+1)+(name?' · '+name:''),duration,tracks}
    })
    function world(clip,time) {
      for(const item of ordered)item.pose=null
      for(const track of clip?.tracks ?? []) {
        const pose=track.item.pose ??= {...track.item}
        pose[track.path]=sample(track,time)
      }
      for(const item of ordered) {
        const local=item.matrix ?? trs(item.pose ?? item)
        item.world=item.parent?multiply(item.parent.world,local):local
        check(item.world.every(n=>Number.isFinite(n) && Math.abs(n)<=1e18),'Transform exceeds preview range.')
      }
      for(const draw of draws)if(draw.bones)for(const bone of draw.bones){
        // glTF skinned positions are in joint world space. Applying the
        // containing mesh's world transform here would transform them twice.
        bone.world=bone.bind?multiply(bone.item.world,bone.bind):bone.item.world
        check(bone.world.every(n=>Number.isFinite(n)&&Math.abs(n)<=1e18),'Skin exceeds preview range.')
      }
    }
    // Use a stable fit throughout each clip so translations remain visible.
    // Sample a bounded number of poses, including short keyframe events.
    const rest={duration:0,tracks:[]}
    function fit(clip) {
      const min=[Infinity,Infinity,Infinity], max=[-Infinity,-Infinity,-Infinity]
      const times=new Set([0])
      if(clip.duration) {
        for(let i=1;i<=24;i++) times.add(clip.duration*i/24)
        for(const track of clip.tracks) {
          for(const time of track.times) {
            times.add(time)
            if(times.size>=64) break
          }
          if(times.size>=64) break
        }
      }
      for(const time of times) {
        world(clip,time)
        for(const draw of bounds) for(let j=0;j<3;j++) {
          const m=draw.world??draw.item.world
          let lo=m[12+j],hi=lo
          for(let k=0;k<3;k++) {
            // Bound the position changes before transforming each joint's box.
            const mesh=draw.morph??draw
            let lower=draw.min[k], upper=draw.max[k]
            if(mesh.targets){
              const values=(mesh.item.pose??mesh.item).weights
              for(let t=0;t<values.length;t++){
                const a=mesh.targets[t].min[k]*values[t], b=mesh.targets[t].max[k]*values[t]
                lower+=Math.min(a,b)
                upper+=Math.max(a,b)
              }
            }
            const a=m[k*4+j]*lower, b=m[k*4+j]*upper
            lo+=Math.min(a,b)
            hi+=Math.max(a,b)
          }
          min[j]=Math.min(min[j],lo)
          max[j]=Math.max(max[j],hi)
        }
      }
      const size=max.map((v,i)=>v-min[i]), span=Math.hypot(...size)
      check(span>1e-12,'Cannot fit a collapsed GLB scene.')
      const s=1.8/span
      return {size,matrix:trs({scale:[s,s,s],rotation:identity,translation:max.map((x,i)=>-s*(x+min[i])/2)})}
    }
    // Bound depth sorting work even on animated, high-poly skins. Sample
    // triangle corners in the current pose, including their joint weights.
    function center(draw,batch) {
      const c=batch.center
      c.fill(0)
      const step=Math.max(1,Math.ceil(batch.count/24))
      let sampled=0
      for(let i=batch.first;i<batch.first+batch.count;i+=step) {
        const x=data[i*3],y=data[i*3+1],z=data[i*3+2]
        const m=draw.palette??draw.matrix
        for(let j=0;j<(draw.palette?4:1);j++){
          const offset=draw.palette?indices[i*4+j]*16:0
          const w=draw.palette?weights[i*4+j]:1
          if(w)for(let k=0;k<3;k++){
            const n=offset+k
            c[k]+=w*(m[n]*x+m[n+4]*y+m[n+8]*z+m[n+12])
          }
        }
        sampled++
      }
      for(let k=0;k<3;k++)c[k]/=sampled
    }
    function pose(index,time) {
      const clip=index===-1?rest:at(clips,index)
      check(Number.isFinite(time) && time>=0 && time<=clip.duration)
      clip.fit ??= fit(clip)
      world(clip,time)
      // Reject extreme poses before touching any visible vertex or palette.
      // A failed scrub must leave the last reviewed pose intact.
      for(const draw of draws)if(draw.targets){
        const values=(draw.item.pose??draw.item).weights
        for(let axis=0;axis<3;axis++){
          let size=Math.max(Math.abs(draw.min[axis]),Math.abs(draw.max[axis]))
          for(let k=0;k<values.length;k++){
            const target=draw.targets[k]
            size+=Math.abs(values[k])*Math.max(Math.abs(target.min[axis]),Math.abs(target.max[axis]))
          }
          check(size<=1e12,'Morphed position exceeds preview range.')
        }
      }
      for(const draw of draws) {
        if(draw.targets){
          const values=(draw.item.pose??draw.item).weights
          if(!draw.applied || values.some((v,i)=>v!==draw.applied[i])){
            const start=draw.first*3
            for(let i=0;i<draw.base.length;i++){
              let x=draw.base[i]
              for(let k=0;k<values.length;k++)x+=draw.targets[k].delta[i]*values[k]
              data[start+i]=x
            }
            draw.applied=values.slice()
            draw.positions=data.subarray(start,start+draw.base.length)
          }
        }
        if(draw.bones) draw.bones.forEach((bone,i)=>draw.palette.set(multiply(clip.fit.matrix,bone.world),16*i))
        else draw.matrix.set(multiply(clip.fit.matrix,draw.item.world))
        for(const batch of draw.batches)if(batch.center)center(draw,batch)
      }
      return clip.fit.size
    }
    const sizeAtOpen=pose(clips.length?0:-1,0)
    return {vertices,triangles,data,draws,clips,pose,size:sizeAtOpen,indices,weights,jointCount,
      uv,colors,textures:surface.textures,materials:[...surface.used.values()]}
  }
  globalThis.glbPreview={parse,decodeTextures}
})()

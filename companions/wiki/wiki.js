// A pure, deterministic data model shared by the local editor and offline tests.
'use strict'
globalThis.GameWiki = (() => {
  const format = 'game-wiki/1'
  const archive = 'game-wiki-archive/1'
  const kinds = ['stats', 'writing', 'gameplay', 'location', 'lore', 'character', 'ability', 'item', 'enemy', 'mechanic']
  const flags = ['private', 'spoiler', 'unreleased']
  const fields = ['id', 'kind', 'title', 'text', 'stats', ...flags]
  const maxBytes = 8 * 1024 * 1024
  const statName = /^[a-zA-Z][a-zA-Z0-9 _-]{0,47}$/
  const compare = (a, b) => a < b ? -1 : a > b ? 1 : 0
  const require = (ok, message = 'Check the file against the Game Wiki schema.') => {
    if (!ok) throw Error(message)
  }
  const object = value => !!value && typeof value === 'object' && !Array.isArray(value)
  function exact(value, keys) {
    require(object(value) && Object.keys(value).length === keys.length &&
      keys.every(k => Object.hasOwn(value, k)), 'Missing or unexpected fields. Include all three visibility flags.')
  }
  function string(value, max, empty = false) {
    require(typeof value === 'string' && value.length <= max && (empty || value.trim()) &&
      !/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\u202a-\u202e\u2066-\u2069\ud800-\udfff]/u.test(value))
    return value
  }
  function checkSize(raw) {
    require(typeof raw === 'string' && new TextEncoder().encode(raw).length <= maxBytes, 'The 8 MiB archive limit was exceeded.')
  }
  // Compare decimal digits before and after JS number conversion. Normalizing
  // the exponent preserves equivalent spellings without expanding huge powers.
  function decimalKey(token) {
    const [base,power='0'] = token.toLowerCase().split('e')
    const [whole,fraction=''] = base.replace(/^-/,'').split('.')
    const value = (whole+fraction).replace(/^0+/,'')
    if (!value) return '0'
    const digits = value.replace(/0+$/,'')
    return (base.startsWith('-') ? '-' : '')+digits+'e'+
      (Number(power)-fraction.length+value.length-digits.length)
  }
  function parse(raw) {
    checkSize(raw)
    let data
    try { data = JSON.parse(raw) } catch { throw Error('Choose a valid UTF-8 JSON document.') }
    // JSON.parse normally accepts duplicate keys. Refuse ambiguity in policy
    // fields, including keys expressed as Unicode escapes.
    const stack = []
    for (const [token] of raw.matchAll(/"(?:\\.|[^"\\])*"(?:\s*:)?|[{}[\]]|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/gu)) {
      if (token === '{' || token === '[') stack.push(new Set())
      else if (token === '}' || token === ']') stack.pop()
      else if (token.endsWith(':')) {
        const key = JSON.parse(token.slice(0, -1))
        const current = stack.at(-1)
        require(!current.has(key), 'Duplicate JSON keys are not allowed.')
        current.add(key)
      } else if (!token.startsWith('"')) {
        const number = Number(token)
        require(token.length<=48 && Math.abs(number)<=Number.MAX_SAFE_INTEGER &&
          decimalKey(token)===decimalKey(String(number)),
          'A JSON number loses precision or exceeds the supported range. Check the original file.')
      }
      require(stack.length <= 10, 'This file is nested too deeply.')
    }
    return data
  }
  function clean(entry) {
    exact(entry, fields)
    require(/^[a-z][a-z0-9-]{0,63}$/.test(string(entry.id, 64)) && kinds.includes(entry.kind))
    const title = string(entry.title, 140)
    const text = string(entry.text, 16000, entry.kind === 'stats')
    require(flags.every(k => typeof entry[k] === 'boolean') && object(entry.stats))
    const keys = Object.keys(entry.stats).sort(compare)
    require(keys.length <= 64 && (keys.length || entry.kind !== 'stats'))
    const stats = Object.fromEntries(keys.map(key => {
      const value = entry.stats[key]
      require(statName.test(key) &&
        Number.isFinite(value) && Math.abs(value) <= Number.MAX_SAFE_INTEGER,
        'Use short statistic names and finite numeric values.')
      return [key, value]
    }))
    return {id: entry.id, kind: entry.kind, title, text, stats,
      private: entry.private, spoiler: entry.spoiler, unreleased: entry.unreleased}
  }
  function provenance(source, version) {
    for (const value of [source, version]) {
      require(/^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,79}$/.test(string(value, 80)),
        'Use short source and version labels without paths or spaces.')
    }
  }
  function decimal(cell, message) {
    require(cell.length <= 48 && /^-?(?:0|[1-9]\d*)(?:\.\d+)?$/.test(cell),message)
    const canonical = cell.includes('.') ? cell.replace(/0+$/,'').replace(/\.$/,'') : cell
    const number = Number(cell)
    require(String(number) === canonical && Math.abs(number) <= Number.MAX_SAFE_INTEGER,message)
    return number
  }
  // One physical line per record. CSV allows quoted commas and doubled
  // quotes, but never falls back to a more permissive parser on errors.
  function cells(line,csv) {
    if (!csv) return line.split('\t',74)
    const row = []
    const field = /(?:"((?:[^"]|"")*)"|([^",]*))(,|$)/y
    do {
      const match = field.exec(line)
      require(match && row.length<73,'Check CSV quotes and column count. Use one physical line per page.')
      row.push(match[1]===undefined ? match[2] : match[1].replaceAll('""','"'))
      if (match[3]!==',') break
    } while (true)
    return row
  }
  // A row supplies a complete page.
  // Never inherit text or visibility from another version of a stat.
  function balance(raw,csv) {
    checkSize(raw)
    const normalized = raw.replace(/^\uFEFF/, '').replace(/\r\n/g,'\n').replace(/\n$/, '')
    const lines = normalized.split('\n',502)
    require(lines.length >= 2 && lines.length <= 501 && !normalized.includes('\r'),
      'Use a table header and 1–500 complete rows, one per page.')
    const columns = cells(lines.shift(),csv)
    const required = ['source','version','id','kind','title','text',...flags]
    const names = columns.filter(k=>k.startsWith('stat.')).map(k=>k.slice(5))
    require(new Set(columns).size === columns.length && required.every(k=>columns.includes(k)) &&
      columns.length === required.length + names.length && names.length > 0 && names.length <= 64 &&
      names.every(name=>statName.test(name) && name.trim() === name),
      'Use each required header once and prefix numeric columns with stat. See balance.tsv.')
    const snapshot = {format, entries:[]}
    for (const [i,line] of lines.entries()) {
      const values = cells(line,csv)
      const here = 'Row '+(i+2)+' · '
      require(values.length === columns.length,here+'Keep one cell for each header, including blanks.')
      const get = key => values[columns.indexOf(key)]
      if (!i) {
        snapshot.source = get('source')
        snapshot.version = get('version')
      }
      require(get('source') === snapshot.source && get('version') === snapshot.version,
        here+'Use one source and version per sheet.')
      const entry = {id:get('id'), kind:get('kind'), title:get('title'), text:get('text'), stats:{}}
      for (const flag of flags) {
        require(['true','false'].includes(get(flag)),here+'Supply true or false for '+flag+'.')
        entry[flag] = get(flag) === 'true'
      }
      for (const name of names) {
        const cell = get('stat.'+name)
        if (!cell) continue
        entry.stats[name] = decimal(cell,here+'Use an exact decimal number for '+name+' or leave it empty.')
      }
      require(Object.keys(entry.stats).length,here+'Include at least one numeric stat.')
      snapshot.entries.push(entry)
    }
    return snapshot
  }
  // Read the standalone subset as data only. Reject unfamiliar syntax even
  // outside public nodes so text inside a script or multiline string cannot
  // masquerade as a declaration. Never echo scene lines in an error.
  function scene(raw) {
    require(typeof raw === 'string' && new TextEncoder().encode(raw).length <= 512*1024,
      'Choose a Godot text scene up to 512 KiB.')
    const lines = raw.replace(/^\uFEFF/,'').replace(/\r\n/g,'\n').split('\n',8193)
    const unsupported = 'Use a standalone Godot 4 scene with simple properties and no links, scripts or resources.'
    require(lines.length <= 8192 && lines.every(s=>s.length<=4096 && !s.includes('\r')) &&
      /^\[gd_scene (?:load_steps=\d+ )?format=3(?: uid="uid:\/\/[a-z0-9]+")?\]$/.test(lines[0]),unsupported)
    const nodes = []
    for (const line of lines.slice(1)) {
      if (!line || line.startsWith(';')) continue
      const header = /^\[node name="[a-zA-Z0-9_ .-]{1,96}" type="[a-zA-Z0-9_]+"( parent="[a-zA-Z0-9_ .\/-]+")?(?: unique_id=\d+)?\]$/.exec(line)
      if (header) {
        require(nodes.length<128 && Boolean(header[1]) === Boolean(nodes.length),unsupported)
        nodes.push(new Map())
        continue
      }
      const prop = /^((?:metadata\/)?[a-zA-Z_][a-zA-Z0-9_]*) = ("[^"\\\x00-\x1f]*"|true|false|-?\d+(?:\.\d+)?|(?:Vector2|Color)\([-0-9., ]+\))$/.exec(line)
      const node = nodes.at(-1)
      require(node && prop && !node.has(prop[1]) && prop[1] !== 'script',unsupported)
      node.set(prop[1],prop[2])
    }
    require(nodes.length,unsupported)
    const label = (node,key) => {
      const value = node.get('metadata/wiki_'+key)
      require(value?.startsWith('"'),'Missing or invalid wiki metadata. Check the scene against balance.tscn.')
      return value.slice(1,-1)
    }
    const source = label(nodes[0],'source'), version = label(nodes[0],'version')
    provenance(source,version)
    const entries = []
    const ids = new Set()
    for (const node of nodes) {
      require(node === nodes[0] || (!node.has('metadata/wiki_source') && !node.has('metadata/wiki_version')),
        'Declare source and version only on the scene root.')
      if (node.has('metadata/wiki_id')) {
        const id = label(node,'id')
        require(!ids.has(id),'Each marked node needs a unique wiki ID.')
        ids.add(id)
      }
      if (!node.has('metadata/wiki_public') || node.get('metadata/wiki_public') === 'false') continue
      require(node.get('metadata/wiki_public') === 'true' &&
        flags.every(k=>['true','false'].includes(node.get('metadata/wiki_'+k))),
        'Marked nodes need explicit public, private, spoiler and unreleased booleans.')
      if (flags.some(k=>node.get('metadata/wiki_'+k) === 'true')) continue
      const id = label(node,'id')
      const title = label(node,'title')
      require(/^[\p{L}\p{N}][\p{L}\p{M}\p{N} '\u2019-]{0,139}$/u.test(title),
        'Use a plain display name as the wiki title.')
      const stats = new Map()
      for (const pair of label(node,'stats').split(',')) {
        const m = /^([a-zA-Z][a-zA-Z0-9 _-]{0,47})=((?:metadata\/)?[a-zA-Z_][a-zA-Z0-9_]*)$/.exec(pair)
        require(m && !stats.has(m[1]) && !m[2].startsWith('metadata/wiki_') && node.has(m[2]),
          'List unique stat names mapped to numeric properties on the same node.')
        stats.set(m[1],decimal(node.get(m[2]),'A selected property is not a supported decimal number.'))
      }
      entries.push({id,kind:'stats',title,text:'',stats:Object.fromEntries(stats),private:false,spoiler:false,unreleased:false})
    }
    return {format,source,version,entries}
  }
  const empty = () => ({format: archive, pages: []})
  const latest = page => page.history.at(-1)
  const encode = book => JSON.stringify(book)
  function bounded(book) {
    require(book.pages.length <= 500 && book.pages.every(p => p.history.length <= 100) &&
      new TextEncoder().encode(encode(book)).length <= maxBytes,
      'Archive limit exceeded. Keep at most 500 pages, 100 revisions per page and 8 MiB.')
    return book
  }
  function snapshot(raw,type,allowEmpty=false) {
    require(['tsv','csv','json','scene'].includes(type),'Choose a JSON snapshot, CSV or TSV balance sheet or Godot scene.')
    const data = type==='scene' ? scene(raw) : type==='json' ? parse(raw) : balance(raw,type==='csv')
    exact(data, ['format', 'source', 'version', 'entries'])
    require(data.format === format && Array.isArray(data.entries) && data.entries.length <= 500)
    require(type==='scene' || data.entries.length > 0 || (type==='json' && allowEmpty),
      'An empty JSON list requires a complete refresh of an existing source.')
    const {source, version} = data
    provenance(source, version)
    const entries = new Map()
    for (const item of data.entries) {
      const entry = clean(item)
      require(!entries.has(entry.id), 'Each ID must be unique within a snapshot.')
      entries.set(entry.id,entry)
    }
    return {source,version,entries}
  }
  function importSnapshot(book, raw, type='json') {
    return importRows(book,snapshot(raw,type),type==='scene')
  }
  function importRows(book, {source,version,entries}, complete) {
    const copy = structuredClone(book)
    const changed = []
    for (const entry of entries.values()) {
      let page = copy.pages.find(p => p.id === entry.id)
      if (!page) {
        page = {id: entry.id, history: [], canon: null, held: false}
        copy.pages.push(page)
      }
      const previous = page.history.find(r => r.edit === 0 && r.source === source && r.version === version)
      if (previous) {
        require(encode(previous.entry) === encode(entry), 'This source version already has different values. Issue a new version.')
        continue
      }
      require(!page.history.length || latest(page).source === source,
        'This page ID belongs to another source. Use its original source or a new ID.')
      page.history.push({source, version, edit: 0, entry})
      delete page.check
      changed.push(page.id)
    }
    copy.pages.sort((a,b) => compare(a.id, b.id))
    const result = {book:copy, source, version, changed:changed.sort(compare)}
    if (complete) {
      // A withdrawal also protects previously approved versions.
      result.held = []
      for (const page of copy.pages) {
        if (latest(page).source !== source || entries.has(page.id)) continue
        if (page.held && page.canon===null && page.check?.state!=='match') continue
        if (page.check?.state==='match') delete page.check
        page.held = true
        page.canon = null
        result.held.push(page.id)
      }
    }
    bounded(copy)
    return result
  }
  // Checks compare only the canonical projection of the selected file to
  // the last import. Do not retain raw input, unimported IDs or candidate prose.
  const sourceIndex = page => page.history.length - 1 - latest(page).edit
  const stale = page => !!page.check && page.check.state !== 'match'
  function checkSource(book,raw,type='json',at=Date.now()) {
    return checkRows(book,snapshot(raw,type),type==='scene',at)
  }
  function checkRows(book,{source,version,entries},complete,at) {
    require(Number.isSafeInteger(at) && at >= 0 && at <= 8640000000000000)
    const copy = structuredClone(book)
    const result = {book:copy,source,version,matched:[],skipped:0,unseen:entries.size,blocked:[]}
    for (const page of copy.pages) {
      const index = sourceIndex(page)
      const original = page.history[index]
      const candidate = entries.get(page.id)
      if (original.source !== source) {
        require(!candidate,'This page ID belongs to another source. Check the selected file.')
        continue
      }
      if (!candidate && !complete) {
        result.skipped++
        continue
      }
      if (candidate) result.unseen--
      const state = !candidate ? 'withdrawn' :
        encode(candidate)!==encode(original.entry) ? 'changed' :
        version!==original.version ? 'version' : 'match'
      page.check = {index,version,at,state}
      if (state==='match') result.matched.push(page.id)
      else {
        // Never lift a hold on a later check. Approval and review are separate.
        page.held = true
        result.blocked.push(page.id)
      }
    }
    require(result.matched.length || result.blocked.length,'No imported pages match this source and selection. Import new pages separately.')
    bounded(copy)
    return result
  }
  // Resolve a fresh user selection by stable source and page IDs. New pages
  // require a separate import, even if present in the selected file.
  function refreshSource(book,source,raw,type='json',at=Date.now(),completeSource=false) {
    const data = snapshot(raw,type,completeSource===true)
    require(data.source===source,'The selected source label does not match. Choose its original source.')
    const ids = new Map(book.pages.map(p=>[p.id,p]))
    const entries = new Map()
    for (const [id,entry] of data.entries) {
      const page = ids.get(id)
      if (!page) continue
      require(latest(page).source===source,'An ID belongs to another source. Check the selected file.')
      const old = page.history.findIndex(r=>!r.edit && r.source===source && r.version===data.version)
      require(old<0 || old===sourceIndex(page),'This version is already historical. Choose the current file.')
      entries.set(id,entry)
    }
    const linked = {...data,entries}
    const complete = type==='scene' || completeSource===true
    const update = importRows(book,linked,complete)
    const check = checkRows(update.book,linked,complete,at)
    return {...check,changed:update.changed,held:update.held||[],unseen:data.entries.size-entries.size}
  }
  const load = (book,raw) => importSnapshot(book,raw).book
  // Offer previous editorial wording only after a checked stats or version
  // refresh. Never copy prior facts, publication flags or approval state.
  function previousWriting(page) {
    if (page.held || page.check?.state!=='match' || page.history.length<3 ||
        page.canon!==page.history.length-2 || latest(page).edit!==0) return null
    const current=latest(page)
    const approved=page.history[page.canon]
    if (!approved.edit || approved.source!==current.source ||
        approved.entry.kind!==current.entry.kind) return null
    const original=page.history[page.canon-approved.edit]
    if (!original || original.edit!==0 || original.source!==current.source ||
        [original,approved,current].some(r=>flags.some(key=>r.entry[key]))) return null
    if (['title','text'].some(key=>original.entry[key]!==current.entry[key]) ||
        ['title','text'].every(key=>approved.entry[key]===current.entry[key])) return null
    return {title:approved.entry.title,text:approved.entry.text}
  }
  function revise(book, id, title, text, restrictions) {
    const copy = structuredClone(book)
    const page = copy.pages.find(p => p.id === id)
    const last = latest(page)
    exact(restrictions, flags)
    const entry = clean({...last.entry, title, text, ...restrictions})
    require(flags.every(flag => !last.entry[flag] || entry[flag]),
      'Existing restrictions require a corrected source version and fresh review.')
    require(encode(entry) !== encode(last.entry), 'Make a change before saving a draft.')
    page.history.push({...last, edit:last.edit+1, entry})
    return bounded(copy)
  }
  function restore(raw) {
    const data = parse(raw)
    exact(data,['format','pages'])
    require(data.format === archive && Array.isArray(data.pages) && data.pages.length <= 500)
    const seen = new Set()
    const pages = data.pages.map(page => {
      const checked = object(page) && Object.hasOwn(page,'check')
      exact(page,checked ? ['id','held','canon','history','check'] : ['id','held','canon','history'])
      require(typeof page.held === 'boolean' && !seen.has(page.id) && Array.isArray(page.history) &&
        page.history.length >= 1 && page.history.length <= 100 &&
        (page.canon === null || (Number.isInteger(page.canon) && page.canon >= 0 && page.canon < page.history.length)))
      seen.add(page.id)
      const sources = new Set()
      let previous
      const history = page.history.map(r => {
        exact(r,['source','version','edit','entry'])
        const {source,version,edit} = r
        provenance(source, version)
        const entry = clean(r.entry)
        require(entry.id === page.id)
        const key = source + '/' + version
        if (edit === 0) {
          require(!previous || source===previous.source, 'Each page must keep its original source.')
          require(!sources.has(key))
          sources.add(key)
        } else {
          require(previous && edit === previous.edit + 1 && source === previous.source && version === previous.version &&
            previous.entry.kind === entry.kind && encode(entry.stats) === encode(previous.entry.stats) &&
            flags.every(flag => !previous.entry[flag] || entry[flag]))
        }
        previous = {source,version,edit,entry}
        return previous
      })
      const restored = {id:page.id, history, canon:page.canon, held:page.held}
      if (checked) {
        exact(page.check,['index','version','at','state'])
        const {index,version,at,state} = page.check
        require(index===sourceIndex(restored) && Number.isSafeInteger(at) && at >= 0 && at <= 8640000000000000)
        provenance(history[index].source,version)
        require(state==='match' || (page.held && ['version','changed','withdrawn'].includes(state)))
        if (state==='match' || state==='version') require((state==='match') === (version===history[index].version))
        restored.check = {index,version,at,state}
      }
      return restored
    })
    return bounded({format:archive,pages:pages.sort((a,b) => compare(a.id,b.id))})
  }
  function diff(left, right) {
    function flatten(r) {
      if (!r) return {}
      const {id,stats,...entry} = r.entry
      return {source:r.source,version:r.version,edit:r.edit,...entry,
        ...Object.fromEntries(Object.entries(stats).map(([k,v]) => ['stats.'+k,v]))}
    }
    const a=flatten(left), b=flatten(right)
    return [...new Set([...Object.keys(a),...Object.keys(b)])].sort(compare)
      .filter(key => a[key] !== b[key]).map(key => [key,a[key],b[key]])
  }
  // Rebuild the patch index from the immutable source rows. Later editorial
  // changes belong to the same patch but are never reported as source changes.
  function patches(book) {
    const groups = new Map()
    for (const page of book.pages) {
      let previous
      for (const [index,r] of page.history.entries()) {
        if (r.edit) continue
        const key = r.source+'/'+r.version
        if (!groups.has(key)) groups.set(key,{key, source:r.source, version:r.version, rows:[]})
        groups.get(key).rows.push({page,index,previous})
        previous = r
      }
    }
    return [...groups.values()].sort((a,b)=>compare(a.key,b.key))
  }
  function blocks(page) {
    const reasons = flags.filter(key => latest(page).entry[key])
    if (stale(page)) reasons.push('source mismatch')
    if (page.held) reasons.push('editor hold')
    if (page.canon !== page.history.length-1) reasons.push('draft')
    return reasons
  }
  const publicPages = book => book.pages.filter(page => !blocks(page).length)
  function retract(book,id) {
    const copy = structuredClone(book)
    const page = copy.pages.find(p=>p.id===id)
    require(page && page.canon!==null,'This page has no approved revision to retract.')
    page.canon = null
    page.held = true
    return bounded(copy)
  }
  function escape(value) {
    return String(value).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;')
      .replaceAll('"','&quot;').replaceAll("'",'&#39;')
  }
  const emptyMessage = 'No pages are currently available.'
  function site(book, emptyReplacement=false) {
    // Revalidate every page, even if a caller bypassed the editor. Only the
    // allowlisted current fields are serialized. Never embed the workspace.
    const verified = restore(encode(book))
    const pages = publicPages(verified)
    if (emptyReplacement === true) {
      require(!pages.length && verified.pages.some(page=>page.held),
        'Only a collection with held pages and no eligible pages can produce an empty replacement.')
    } else require(pages.length, 'No approved public pages are ready.')
    const content = pages.map((page,i) => {
      const e = latest(page).entry
      const facts = Object.entries(e.stats).map(([k,v]) => '<dt>'+escape(k)+'</dt><dd>'+escape(v)+'</dd>').join('')
      return '<article id="page-'+(i+1)+'"><small>'+escape(e.kind)+'</small><h2>'+escape(e.title)+'</h2><p>'+escape(e.text)+'</p><dl>'+facts+'</dl></article>'
    })
    const links = pages.map((page,i) => '<a href="#page-'+(i+1)+'">'+escape(latest(page).entry.title)+'</a>')
    return '<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">'+
      '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; base-uri \'none\'; form-action \'none\'">'+
      '<title>Game Wiki</title><style>body{max-width:48rem;margin:auto;padding:6vw;color:#142f30;background:#f6f3eb;font:1.1rem/1.65 system-ui;overflow-wrap:anywhere}h1,h2{font:normal 2.3rem Georgia;margin:.4em 0}h1{font-size:3.4rem}small{letter-spacing:.13em;text-transform:uppercase}a{display:inline-block;margin-right:1.2em;color:#086357}article{margin-top:2rem;padding-top:2rem;border-top:1px solid #bcc9c4}p{white-space:pre-wrap}dl{display:grid;grid-template-columns:1fr 1fr;font-variant-numeric:tabular-nums}dd{font-weight:bold}</style>'+
      '<main><h1>Game Wiki</h1>'+(pages.length ? '<nav>'+links.join('')+'</nav>'+content.join('') :
        '<p>'+emptyMessage+'</p>')+'</main></html>'
  }
  return Object.freeze({empty,load,importSnapshot,checkSource,refreshSource,stale,restore,previousWriting,revise,retract,diff,patches,blocks,latest,encode,site,emptyMessage,publicPages,maxBytes,flags:Object.freeze(flags)})
})()

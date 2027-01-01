'use strict'
const wiki = globalThis.GameWiki
const $ = id => document.getElementById(id)
let book = wiki.empty()
let selected = ''
let viewing = 0
let dirty = false
let operation
let refreshTarget
let reviewing
let patchIndex
const current = () => book.pages.find(page => page.id === selected)
const editing = () => !$('draft').hidden
const setNotice = text => { $('notice').textContent = text }
function element(tag, text, style) {
  const node = document.createElement(tag)
  if (text !== undefined) node.textContent = text
  if (style) node.className = style
  return node
}
function describe(r, i, page) {
  return 'Revision '+(i+1)+' · '+r.source+' / '+r.version+
    (r.edit ? ' · Edit '+r.edit : '')+(page.canon===i ? ' · Canon' : '')
}
function reading(entry, showTitle) {
  const nodes = showTitle ? [element('small',entry.kind),element('h3',entry.title)] : []
  nodes.push(element('p',entry.text))
  const facts = element('dl')
  for (const [key,value] of Object.entries(entry.stats)) facts.append(element('dt',key),element('dd',value))
  return [...nodes,facts]
}
function library() {
  $('pages').replaceChildren()
  const q = $('search').value.trim().toLowerCase()
  const mode = $('filter').value
  for (const page of book.pages) {
    const e = wiki.latest(page).entry
    const reasons = wiki.blocks(page)
    if (!(e.title+' '+e.id).toLowerCase().includes(q) ||
      (mode==='draft' && !reasons.includes('draft')) ||
      (mode==='held' && !reasons.some(r=>r!=='draft')) ||
      (mode==='stale' && !wiki.stale(page)) ||
      (mode==='unchecked' && page.check) ||
      (mode==='writing' && !wiki.previousWriting(page)) ||
      (mode==='public' && reasons.length)) continue
    const button = element('button',e.title)
    button.append(element('span',reasons.join(' · ') || 'Ready to export'))
    if (page.id===selected) button.setAttribute('aria-current','true')
    button.addEventListener('click',()=>{ if (leaveDraft()) select(page.id) })
    $('pages').append(button)
  }
  $('count').textContent = $('pages').children.length+' / '+book.pages.length
}
function diff() {
  const page = current()
  const previous = page.history[Number($('base').value)]
  const changes = wiki.diff(previous, page.history[viewing])
  $('diff').replaceChildren()
  if (!changes.length) $('diff').append(element('p','No field changes.'))
  for (const [key,before,after] of changes) {
    const row = element('div',undefined,'change')
    row.append(element('strong',key))
    for (const [label,value] of [['Before',before],['Viewing',after]]) {
      const box = element('div',undefined,'value')
      box.append(element('span',label,'note'),document.createTextNode(value === undefined ? 'Absent' : String(value)))
      row.append(box)
    }
    $('diff').append(row)
  }
}
function showPatch() {
  const patch = patchIndex[$('patch').selectedIndex]
  const list = $('changes')
  list.replaceChildren()
  let added = 0
  let changed = 0
  for (const {page,index,previous} of patch.rows) {
    const r = page.history[index]
    const button = element('button',r.entry.title)
    const changes = wiki.diff(previous,r).filter(([key])=>key !== 'source' && key !== 'version')
    if (!previous) added++
    else if (changes.length) changed++
    const status = index === page.history.length-1 ? wiki.blocks(page).join(' · ') || 'Ready to export' :
      ['History', ...wiki.flags.filter(flag=>r.entry[flag])].join(' · ')
    button.append(element('span',r.entry.kind+' · '+status))
    const deltas = changes.map(([key,before,after])=>{
      if (key.startsWith('stats.')) return key.slice(6)+' '+(before ?? '—')+' → '+(after ?? '—')
      if (wiki.flags.includes(key)) return key+(after ? ' added' : ' removed')
      return key+' changed'
    })
    button.append(element('span',previous ? deltas.join('  ·  ') || 'No field changes' : 'New page','delta'))
    button.onclick = ()=>{
      $('patches').close()
      $('search').value = ''
      $('filter').value = 'all'
      select(page.id,index)
      $('base').value = String(previous ? page.history.indexOf(previous) : -1)
      $('compare').open = true
      diff()
      $('revision').focus()
    }
    list.append(button)
  }
  $('patch-count').textContent = added+' new · '+changed+' changed · '+(patch.rows.length-added-changed)+' unchanged'
  list.scrollTop = 0
}
$('history').onclick = ()=>{
  if (editing()) return setNotice('Finish your draft before opening patch history.')
  const r = current().history[viewing]
  patchIndex = wiki.patches(book)
  $('patch').replaceChildren(...patchIndex.map(p=>new Option(p.source+' / '+p.version,p.key)))
  $('patch').value = r.source+'/'+r.version
  showPatch()
  $('patches').showModal()
}
$('patch').onchange = showPatch
$('dismiss').onclick = ()=>$('patches').close()
$('patches').onclose = ()=>{
  patchIndex = undefined
  $('changes').replaceChildren()
  $('patch').replaceChildren()
}
function removedFlags(page) {
  const r = wiki.latest(page)
  const previous = page.history[page.history.length-2-r.edit]
  return wiki.flags.filter(flag=>previous?.entry[flag] && !r.entry[flag])
}
function sourceStatus(page) {
  if (!page.check) return 'Latest import unchecked. Choose Check source to compare it with a local file.'
  const {index,version,at,state} = page.check
  const result = {
    match:'Source fields match.',
    changed:'Source fields changed.',
    version:'Version changed with identical fields.',
    withdrawn:'Missing from the complete source.'
  }[state]
  return 'Revision '+(index+1)+' checked against '+page.history[index].source+' / '+version+
    ' · '+new Date(at).toLocaleString()+'. '+result+
    (wiki.stale(page) ? ' Check the correct file again or import a corrected new version before releasing the hold.' : '')
}
function showSource() {
  const source = $('source-label').value
  const pages = book.pages.filter(p=>wiki.latest(p).source===source)
  const stale = pages.filter(wiki.stale).length
  const unchecked = pages.filter(p=>!p.check).length
  $('source-count').textContent = pages.length+' linked · '+(pages.length-stale-unchecked)+
    ' matched · '+stale+' mismatched · '+unchecked+' unchecked · '+pages.filter(p=>p.held).length+' on hold'
  const list = $('source-pages')
  list.replaceChildren()
  for (const page of pages) {
    const latest = wiki.latest(page)
    const button = element('button', latest.entry.title+' · '+latest.version)
    button.append(element('span',sourceStatus(page),wiki.stale(page)?'stale':''),
      element('span',wiki.blocks(page).join(' · ') || 'Ready to export'))
    button.onclick = ()=>{
      $('source-review').close()
      $('search').value = ''
      $('filter').value = 'all'
      select(page.id)
      $('revision').focus()
    }
    list.append(button)
  }
  list.scrollTop = 0
}
$('sources').onclick = ()=>{
  if (editing()) return setNotice('Finish your draft before reviewing sources.')
  const labels = [...new Set(book.pages.map(page=>wiki.latest(page).source))].sort()
  $('source-label').replaceChildren(...labels.map(label=>new Option(label,label)))
  $('source-label').value = wiki.latest(current()).source
  showSource()
  $('source-review').showModal()
}
$('source-label').onchange = () => {
  $('complete-source').checked = false
  showSource()
}
$('source-close').onclick = ()=>$('source-review').close()
$('source-review').onclose = () => {
  $('complete-source').checked = false
  $('source-pages').replaceChildren()
}
function select(id,index) {
  selected = id
  const page = current()
  library()
  $('empty').hidden = !!page
  $('editor').hidden = !page
  $('save').disabled = !book.pages.length
  $('history').disabled = !page
  $('check').disabled = !page
  $('sources').disabled = !page
  $('export').disabled = !wiki.publicPages(book).length
  $('replacement').hidden = !$('export').disabled || !book.pages.some(p=>p.held)
  if (!page) return
  viewing = index ?? page.history.length-1
  const r = page.history[viewing]
  $('kind').textContent = r.entry.kind+' · '+page.id
  $('title').textContent = r.entry.title
  $('origin').textContent = describe(r,viewing,page)
  $('freshness').hidden = viewing !== page.history.length-1
  $('freshness').classList.toggle('stale',wiki.stale(page))
  $('freshness').textContent = sourceStatus(page)
  $('state').textContent = viewing!==page.history.length-1 ? 'History · read only' :
    (wiki.blocks(page).join(' · ') || 'Approved for export')
  $('revision').replaceChildren()
  $('base').replaceChildren(new Option('Empty page','-1'))
  page.history.forEach((item,i)=>{
    $('revision').add(new Option(describe(item,i,page),String(i)))
    if (i!==viewing) $('base').add(new Option(describe(item,i,page),String(i)))
  })
  $('revision').value = String(viewing)
  $('base').value = String(page.canon!==null && page.canon<viewing ? page.canon : viewing-1)
  $('reading').replaceChildren(...reading(r.entry,false))
  $('controls').hidden = viewing!==page.history.length-1
  $('writing-offer').hidden = !wiki.previousWriting(page)
  const removed = removedFlags(page)
  $('restriction-warning').hidden = !removed.length
  $('restriction-warning').textContent = 'Source removed '+removed.join(', ')+'. Check every field before approving this revision.'
  $('approve').textContent = page.canon===viewing ? 'Withdraw approval' : 'Approve as canon'
  $('retract').hidden = page.canon===null
  $('retract').textContent = page.canon===null ? '' : 'Retract revision '+(page.canon+1)+' and hold…'
  $('hold').textContent = page.held ? 'Remove editor hold' : 'Hold from export'
  $('hold').disabled = page.held && wiki.stale(page)
  diff()
}
function leaveDraft() {
  if (!editing()) return true
  if (!confirm('Discard the unsaved draft changes?')) return false
  $('draft').hidden = true
  $('controls').hidden = false
  return true
}
function changed(message) {
  dirty = true
  setNotice(message+' Save an archive to keep these changes.')
  select(selected)
}
function download(name, type, data) {
  const link = element('a')
  const url = URL.createObjectURL(new Blob([data],{type}))
  link.href = url
  link.download = name
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(()=>URL.revokeObjectURL(url),30000)
}
for (const action of ['import','open','scene','check','refresh']) $(action).onclick=()=>{
  if (action==='scene' && !confirm('Read one standalone .tscn file as text? Only public stats become drafts. Use a dedicated source label. Pages from that source missing from the public set will lose approval and go on hold.')) return
  if (!leaveDraft()) return
  operation = action
  if (action==='refresh') {
    refreshTarget = {source:$('source-label').value, complete:$('complete-source').checked}
    $('source-review').close()
  }
  $('file').accept = action==='open' ? '.json' : action==='scene' ? '.tscn' :
    ['check','refresh'].includes(action) ? '.json,.tsv,.csv,.tscn' : '.json,.tsv,.csv'
  $('file').value = ''
  $('file').click()
}
$('file').onchange = async () => {
  const file = $('file').files[0]
  if (!file) return
  $('file').value = ''
  const op = operation
  const target = refreshTarget
  refreshTarget = undefined
  try {
    const type = op==='scene' || (['check','refresh'].includes(op) && /\.tscn$/i.test(file.name)) ? 'scene' :
      /\.tsv$/i.test(file.name) ? 'tsv' : /\.csv$/i.test(file.name) ? 'csv' : 'json'
    if (type==='scene' && (!/\.tscn$/i.test(file.name) || file.size>512*1024))
      throw Error('Choose a .tscn file up to 512 KiB.')
    if (file.size>wiki.maxBytes) throw Error('Choose a file up to 8 MiB.')
    const before = wiki.encode(book)
    const raw = new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer())
    if (before!==wiki.encode(book)) throw Error('The collection changed. Choose the file again.')
    if (editing()) throw Error('Finish the current draft before importing.')
    let first
    if (op==='open') {
      const restored = wiki.restore(raw)
      if (!confirm('Open a trusted private archive including its approvals? This replaces the current in-memory collection.')) return
      book = restored
      dirty = false
      setNotice('Archive opened. Verify inherited approvals before exporting.')
    } else if (op==='refresh') {
      const {source,complete} = target
      const result = wiki.refreshSource(book,source,raw,type,Date.now(),complete)
      const title = source+' / '+result.version+' · '+result.changed.length+' new drafts · '+
        result.held.length+' approvals withdrawn or held · '+result.skipped+' omitted · '+result.unseen+' new IDs skipped.'
      const missing = result.blocked
      const warning = missing.length ? '\n\nWithdraw approval and hold '+missing.length+' missing page(s)? '+
        missing.slice(0,10).join(', ')+(missing.length>10?' …':'') : ''
      if (!confirm('Refresh the linked pages?\n\n'+title+warning+
        '\n\nReview the source label and version. Previous editorial text stays in history. Existing holds remain. Cancel keeps the current collection.'))
        return setNotice('Refresh cancelled. The collection is unchanged.')
      book = result.book
      first = result.changed[0] || result.blocked[0] || result.matched[0]
      dirty = true
      setNotice(title+' Review changes in Patch history. Save a private archive to keep the refresh.')
    } else if (op==='check') {
      const result = wiki.checkSource(book,raw,type)
      book = result.book
      first = result.blocked[0] || result.matched[0]
      dirty = true
      setNotice(result.source+' / '+result.version+' · '+result.matched.length+' matched · '+result.blocked.length+
        ' held for mismatch · '+result.skipped+' omitted from this check · '+result.unseen+
        ' new entries skipped. Existing holds stay in place. Save a private archive to keep the check.')
    } else {
      const result = wiki.importSnapshot(book,raw,type)
      if (!result.changed.length && !result.held?.length) return setNotice(
        op==='scene' ? 'No new public stats or changes to holds.' : 'This snapshot is already in the archive. No revisions changed.')
      if (result.held?.length && !confirm(result.source+' · '+result.held.length+' previously listed page(s) are missing from the public set. Import and withdraw their approvals? Cancel leaves the library unchanged.')) return
      book = result.book
      first = result.changed[0] || result.held[0]
      dirty = true
      setNotice(result.source+' / '+result.version+' · '+result.changed.length+' new draft'+(result.changed.length===1?'':'s')+
        (result.held ? ' · '+result.held.length+' newly held. Review the changes and save an archive.' :
          '. Review patch history and save an archive. Omitted pages are unchanged.'))
    }
    $('search').value = ''
    $('filter').value = 'all'
    select(first || book.pages.find(p=>wiki.blocks(p).includes('draft'))?.id || book.pages[0]?.id || '')
  } catch(error) { setNotice(error.message) }
}
$('search').oninput = library
$('filter').onchange = library
$('revision').onchange = () => {
  if (leaveDraft()) select(selected,Number($('revision').value))
  else $('revision').value = String(viewing)
}
$('base').onchange = diff
function startDraft(writing) {
  if (editing() || viewing!==current().history.length-1) return
  const e = wiki.latest(current()).entry
  $('controls').hidden = true
  $('draft').hidden = false
  $('heading').value = writing?.title ?? e.title
  $('copy').value = writing?.text ?? e.text
  for (const key of wiki.flags) $(key).checked = $(key).disabled = e[key]
  $('heading').focus()
}
$('edit').onclick = () => startDraft()
$('reuse').onclick = () => {
  const writing = wiki.previousWriting(current())
  if (!writing) return
  startDraft(writing)
  setNotice('Review the previous canon wording against the new stats. Approval is separate.')
}
$('draft').onsubmit = event => {
  event.preventDefault()
  try {
    book = wiki.revise(book,selected,$('heading').value,$('copy').value,
      Object.fromEntries(wiki.flags.map(k=>[k,$(k).checked])))
    $('draft').hidden = true
    changed('Draft saved in memory.')
  } catch(error) { setNotice(error.message) }
}
$('cancel').onclick = () => { if (leaveDraft()) select(selected) }
$('approve').onclick = () => {
  const page = current()
  const withdraw = page.canon===viewing
  const removed = removedFlags(page)
  const warning = removed.length ? 'The source removed '+removed.join(', ')+'. Verify that the material can be shared.\n\n' : ''
  if (!withdraw && !confirm(warning+'Approve this exact revision as canon? Restricted pages stay excluded from export.')) return
  page.canon = withdraw ? null : viewing
  changed(withdraw ? 'Approval withdrawn.' : 'Revision approved.')
}
$('hold').onclick = () => {
  const page = current()
  if (page.held && !confirm('Remove the editor hold? An approved unrestricted page will become eligible for export.')) return
  page.held = !page.held
  changed('Editor hold updated.')
}
$('retract').onclick = () => {
  const page = current()
  if (editing() || !page || viewing!==page.history.length-1 || page.canon===null) return
  if (!confirm('Retract approval for revision '+(page.canon+1)+' and hold this page from export?\n\nThe current draft and private history stay intact. Existing downloads are unchanged.')) return
  book = wiki.retract(book,selected)
  changed('Approval retracted and editor hold applied. Review a replacement website to update your offline copy.')
}
$('save').onclick = () => {
  if (editing()) return setNotice('Finish your draft before saving an archive.')
  if (!confirm('Save a private archive containing every revision, including restricted material? Keep it outside the public website.')) return
  download('game-wiki-private.json','application/json',wiki.encode(book))
  dirty = false
  setNotice('Archive download requested. Check that it saved before closing.')
}
function preview(emptyReplacement) {
  if (editing()) return setNotice('Finish your draft before reviewing the website.')
  const pages = wiki.publicPages(book)
  if (emptyReplacement ? pages.length || !book.pages.some(p=>p.held) : !pages.length) return
  reviewing = {snapshot:wiki.encode(book),emptyReplacement}
  const unchecked = pages.filter(p=>!p.check).length
  $('summary').textContent = pages.length+' included · '+(book.pages.length-pages.length)+' excluded. '+
    unchecked+' included without a source check. Checks reflect the file selected at the time. Only these fields will be visible.'
  $('public').replaceChildren()
  if (emptyReplacement) {
    $('summary').textContent = 'This replacement contains no pages. Existing copies remain unchanged until you replace them yourself.'
    $('public').append(element('h3','Game Wiki'),element('p',wiki.emptyMessage))
  }
  for (const page of pages) {
    const article = element('article')
    article.append(...reading(wiki.latest(page).entry,true))
    $('public').append(article)
  }
  $('reviewed').checked = false
  $('download').disabled = true
  $('preview').showModal()
}
$('export').onclick = () => preview(false)
$('replacement').onclick = () => preview(true)
$('reviewed').onchange = () => { $('download').disabled = !$('reviewed').checked }
$('download').onclick = () => {
  if (!$('reviewed').checked || !$('preview').open) return
  try {
    if (reviewing.snapshot !== wiki.encode(book)) throw Error('The collection changed. Review the export again.')
    download('game-wiki.html','text/html;charset=utf-8',wiki.site(book,reviewing.emptyReplacement))
    setNotice('Local website download requested. Nothing was published.')
  } catch(error) { setNotice(error.message) }
  $('preview').close()
}
$('close').onclick = () => $('preview').close()
window.addEventListener('beforeunload',event=>{
  if (dirty || editing()) { event.preventDefault(); event.returnValue = true }
})

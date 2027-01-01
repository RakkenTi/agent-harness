// Classic offline script. Only local, signature-checked File objects get blob URLs.
;(() => {
  'use strict'
  const MB = 1024 * 1024
  const MAX_FILES = 24
  const MAX_HASH = 64 * MB
  const MAX_PIXELS = 32_000_000
  const extensions = {
    png: 'image/png',
    jpg: 'image/jpeg',
    jpeg: 'image/jpeg',
    gif: 'image/gif',
    webp: 'image/webp',
    mp4: 'video/mp4',
    mov: 'video/quicktime',
    m4v: 'video/mp4',
    webm: 'video/webm',
    mp3: 'audio/mpeg',
    wav: 'audio/wav',
    ogg: 'audio/ogg',
    oga: 'audio/ogg',
    opus: 'audio/ogg',
    flac: 'audio/flac',
    m4a: 'audio/mp4',
  }
  const accept = [...Object.keys(extensions),'html','htm']
    .map((ext) => '.' + ext)
    .join(',')
  const clamp = (n) => Math.min(1, Math.max(0, n))
  const clock = (seconds) => {
    const ms = Math.round(seconds * 1000)
    return (
      Math.floor(ms / 60000) +
      ':' +
      String(Math.floor(ms / 1000) % 60).padStart(2, '0') +
      '.' +
      String(ms % 1000).padStart(3, '0')
    )
  }
  const pct = (n) => (100 * n).toFixed(1) + '%'

  function pixels(b, view, mime) {
    const tag = (i, s) =>
      b[i] === s.charCodeAt(0) && [...s].every((c, j) => b[i + j] === c.charCodeAt(0))
    const area = (w, h) => (w && h && w <= 32768 && h <= 32768 ? w * h : 0)
    if (mime === 'image/png' && tag(0, '\x89PNG\r\n\x1a\n') && tag(12, 'IHDR'))
      return area(view.getUint32(16), view.getUint32(20))
    if (mime === 'image/gif' && (tag(0, 'GIF87a') || tag(0, 'GIF89a')))
      return area(view.getUint16(6, true), view.getUint16(8, true))
    if (mime === 'image/webp' && tag(0, 'RIFF') && tag(8, 'WEBP')) {
      if (tag(12, 'VP8X'))
        return area(1 + (view.getUint32(24, true) & 0xffffff), 1 + (view.getUint32(26, true) >>> 8))
      if (tag(12, 'VP8L') && b[20] === 47) {
        const bits = view.getUint32(21, true)
        return area(1 + (bits & 16383), 1 + ((bits >>> 14) & 16383))
      }
      if (tag(12, 'VP8 ') && tag(23, '\x9d\x01\x2a'))
        return area(view.getUint16(26, true) & 16383, view.getUint16(28, true) & 16383)
    }
    if (mime === 'image/jpeg' && tag(0, '\xff\xd8')) {
      let i = 2
      while (i + 9 < b.length && b[i] === 255) {
        while (b[i] === 255) i++
        const marker = b[i++]
        if ([192, 193, 194].includes(marker)) return area(view.getUint16(i + 3), view.getUint16(i + 5))
        const size = view.getUint16(i)
        if (size < 2 || marker === 218 || marker === 217) break
        i += size
      }
    }
    return 0
  }

  // The template is inert. Never adopt any input node, copy attributes, use
  // the document's markup in the visible DOM, or create a blob URL for HTML.
  async function documentBlocks(file) {
    if (file.size > 512 * 1024) return
    const input = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
    if (input.includes('\0')) return
    const template = document.createElement('template')
    template.innerHTML = input
    const blocks = []
    const omit = new Set('head title script style noscript iframe object embed svg math canvas template form audio video'.split(' '))
    const containers = new Set('article main nav header footer aside section div table tr ul ol dl figure'.split(' '))
    const types = new Set('h1 h2 h3 h4 h5 h6 p li blockquote pre td th dt dd figcaption'.split(' '))
    let count = 0, parts = []
    function flush(kind) {
      const raw = parts.join('')
      parts = []
      const text = (kind === 'pre' ? raw : raw.replace(/\s+/g, ' ')).trim()
      if (text) blocks.push({ kind, text })
      if (blocks.length > 512) throw Error('Too many text blocks.')
    }
    function visit(node, depth, kind) {
      if (++count > 4096 || depth > 48) throw Error('Complex document.')
      if (node.nodeType === 3) { parts.push(node.data); return }
      if (node.nodeType !== 1 || node.namespaceURI !== 'http://www.w3.org/1999/xhtml') return
      const tag = node.localName
      if (omit.has(tag) || node.hidden) return
      if (tag === 'br') { parts.push('\n'); return }
      const block = containers.has(tag) || types.has(tag)
      if (block) flush(kind)
      const next = types.has(tag) ? tag : kind
      for (const child of node.childNodes) visit(child, depth+1, next)
      if (block) flush(next)
    }
    for (const node of template.content.childNodes) visit(node, 1, 'p')
    flush('p')
    if (blocks.length) return { file, kind: 'html', blocks, draft: '', position: 0 }
  }

  async function inspect(file) {
    if (!(file instanceof File) || !file.size || file.size > 2048 * MB) return
    if (!/\.[a-z0-9]+$/i.test(file.name) || /[\x00-\x1f\\/\u202a-\u202e\u2066-\u2069]/.test(file.name))
      return
    const ext = file.name.split('.').pop().toLowerCase()
    if (ext === 'html' || ext === 'htm') return documentBlocks(file)
    if (!Object.hasOwn(extensions, ext) || /html|svg|xml/i.test(file.type)) return
    const mime = extensions[ext],
      kind = mime.split('/')[0]
    if (kind === 'image' && file.size > 32 * MB) return
    const header = await file.slice(0, mime === 'image/jpeg' ? 256 * 1024 : 64).arrayBuffer()
    const b = new Uint8Array(header)
    const tag = (i, s) => [...s].every((c, j) => b[i + j] === c.charCodeAt(0))
    let small = false
    if (kind === 'image') {
      const count = pixels(b, new DataView(header), mime)
      if (!count || count > MAX_PIXELS) return
      small = count <= 1_000_000 && file.size <= MB
    } else {
      const valid = {
        'video/webm': tag(0, '\x1aE\xdf\xa3'),
        'video/mp4': tag(4, 'ftyp'),
        'video/quicktime': tag(4, 'ftyp') || tag(4, 'moov') || tag(4, 'mdat'),
        'audio/mp4': tag(4, 'ftyp'),
        'audio/ogg': tag(0, 'OggS'),
        'audio/wav': tag(0, 'RIFF') && tag(8, 'WAVE'),
        'audio/flac': tag(0, 'fLaC'),
        'audio/mpeg': tag(0, 'ID3') || (b[0] === 255 && (b[1] & 224) === 224),
      }
      if (!valid[mime]) return
    }
    return { file, kind, small, mime, draft: '', position: 0 }
  }

  function el(tag, cls, text) {
    const node = document.createElement(tag)
    if (cls) node.className = 'mr-' + cls
    if (text != null) node.textContent = text
    return node
  }
  function button(text, handler, cls) {
    const b = el('button', cls, text)
    b.type = 'button'
    b.addEventListener('click', handler)
    return b
  }
  function label(node, name) {
    node.setAttribute('aria-label', name)
    return node
  }

  // The full file is hashed, never just the inspected header or rendered pixels.
  async function hash(file) {
    if (file.size > MAX_HASH || !window.crypto?.subtle) return null
    const bytes = await file.arrayBuffer()
    const digest = await window.crypto.subtle.digest('SHA-256', bytes)
    return [...new Uint8Array(digest)].map((n) => n.toString(16).padStart(2, '0')).join('')
  }

  // Keep the overview small and independent of the playback element.
  async function waveform(file, alive) {
    const context = new OfflineAudioContext(1, 1, 16000)
    const bytes = await file.arrayBuffer()
    if (!alive()) return
    const decoded = await context.decodeAudioData(bytes)
    if (
      !alive() ||
      !decoded.length ||
      decoded.length > 16000 * 180 ||
      decoded.duration > 180 ||
      decoded.numberOfChannels > 8
    )
      return
    const bins = new Float32Array(512)
    for (let ch = 0; ch < decoded.numberOfChannels; ch++) {
      const samples = decoded.getChannelData(ch)
      for (let i = 0; i < samples.length; i++) {
        const index = Math.floor((i * bins.length) / samples.length)
        bins[index] = Math.max(bins[index], Math.abs(samples[i]))
      }
    }
    return bins
  }

  function mount(container, { annotate, notice }) {
    let dead = false,
      loading = false,
      serial = 0,
      saving = false
    let waveQueue = Promise.resolve()
    let current, other
    const files = [],
      views = []
    const root = el('div', 'review')
    const bar = el('div', 'bar'),
      input = el('input'),
      gallery = el('div', 'gallery')
    const stage = el('div', 'stage'),
      summary = el('small', 'hint')
    const compare = label(el('select'), 'Compare with another version')
    const compareLabel = el('label', 'compare', 'Compare with')
    compareLabel.append(compare)
    input.type = 'file'
    input.multiple = true
    input.accept = accept
    input.hidden = true
    const choose = button('Add media', () => input.click(), 'primary')
    input.addEventListener('change', () => {
      const selected = Array.from(input.files)
      input.value = ''
      open(selected)
    })
    compare.addEventListener('change', () => {
      other = files.find((item) => String(item.id) === compare.value)
      render()
    })
    bar.append(choose, input, compareLabel, summary)
    root.append(bar, gallery, stage)
    container.replaceChildren(root)

    function pause() {
      for (const view of views) view.player?.pause()
    }
    function visibility() {
      if (document.hidden) pause()
    }
    document.addEventListener('visibilitychange', visibility)
    window.addEventListener('pagehide', pause)
    function clearViews() {
      for (const view of views) view.dispose()
      views.length = 0
      stage.replaceChildren()
    }
    function url(item) {
      return (item.url ??= URL.createObjectURL(item.file.slice(0, item.file.size, item.mime)))
    }
    function release(item) {
      if (item.url) URL.revokeObjectURL(item.url)
      item.url = undefined
    }
    async function open(selected, source) {
      if (dead) return
      if (loading) return notice('Media is still loading. Choose the files again when it finishes.')
      loading = true
      choose.disabled = true
      let first,
        rejected = 0
      try {
        for (const file of selected) {
          if (files.length >= MAX_FILES) {
            rejected++
            break
          }
          let item
          try {
            item = await inspect(file)
          } catch {
            /* unreadable or incomplete header */
          }
          if (dead) return
          if (!item) {
            rejected++
            continue
          }
          item.source = source
          item.id = ++serial
          files.push(item)
          first ??= item
        }
        if (first) {
          current = first
          other = undefined
          render()
        }
        if (rejected)
          notice(
            'Some items were skipped. Choose up to 24 files. Images must fit 32 MiB and 32 megapixels, audio and video 2 GiB, and UTF-8 HTML 512 KiB and 512 text blocks.',
          )
      } finally {
        loading = false
        choose.disabled = files.length >= MAX_FILES
      }
    }
    function render() {
      clearViews()
      gallery.replaceChildren()
      compare.replaceChildren(el('option', null, 'Single view'))
      compare.firstChild.value = ''
      compareLabel.hidden = files.length < 2
      choose.disabled = loading || files.length >= MAX_FILES
      summary.textContent = files.length
        ? files.length + ' / ' + MAX_FILES + ' files · Notes stay with the marked version.'
        : 'Select images, videos, audio or HTML text to review locally.'
      if (!current) return
      for (const item of files) {
        const title = '#' + item.id + ' · ' + item.file.name
        const chip = button(
          '',
          () => {
            if (item === current) return
            if (item === other) other = current
            current = item
            render()
            gallery.querySelector('[aria-pressed="true"]')?.focus()
          },
          'chip',
        )
        chip.setAttribute('aria-pressed', String(item === current))
        chip.title = title
        if (item.small) {
          const img = el('img')
          img.alt = ''
          img.loading = 'lazy'
          img.src = url(item)
          chip.append(img)
        } else chip.append(el('small', null, item.kind))
        chip.append(el('span', null, title))
        gallery.append(chip)
        if (item !== current) {
          const opt = el('option', null, title)
          opt.value = String(item.id)
          opt.selected = item === other
          compare.append(opt)
        }
      }
      for (const item of [current, other]) if (item) display(item)
    }

    function display(item) {
      const { file, kind } = item
      const name = '#' + item.id + ' · ' + file.name
      const card = label(el('section', 'card'), name),
        head = el('div', 'head')
      const meta = el('small', 'hint', 'Loading media…')
      const close = button('Remove', () => {
        if (item.draft.trim() && !window.confirm('Discard this unsaved note and remove the preview?'))
          return
        files.splice(files.indexOf(item), 1)
        if (current === item) current = other ?? files[0]
        other = undefined
        release(item)
        render()
        choose.focus()
      })
      head.append(el('strong', null, name), close)
      card.append(head, meta)
      stage.append(card)
      let alive = true,
        ready = false,
        pending = false,
        resize
      const web = kind === 'html'
      const asset = web ? el('div','page') : el(kind === 'image' ? 'img' : kind)
      const player = kind === 'audio' || kind === 'video' ? asset : null
      const view = {
        player,
        dispose() {
          alive = false
          resize?.disconnect()
          if (web) item.position = asset.scrollTop
          if (player) {
            player.pause()
            if (Number.isFinite(player.currentTime)) item.position = player.currentTime
          }
          asset.removeAttribute('src')
          player?.load()
          if (!item.small) release(item)
        },
      }
      views.push(view)
      const point = el('small', 'hint')
      const clear = button('Clear mark', () => {
        item.mark = undefined
        refresh()
      })
      const note = label(el('textarea', 'note'), 'Note for ' + name)
      note.rows = 2
      note.maxLength = 2000
      note.placeholder = 'What should change in this version?'
      note.value = item.draft
      note.addEventListener('input', () => {
        item.draft = note.value
        refresh()
      })
      const save = button(
        'Add note',
        async () => {
          if (!ready || !item.draft.trim() || !alive) return
          if (saving) return notice('Wait for the previous note to finish, then try again.')
          markTime()
          const text = item.draft.trim(),
            mark = item.mark
          saving = pending = true
          save.disabled = true
          save.textContent = 'Preparing note…'
          try {
            const sha256 = (item.sha256 ??= await hash(file))
            if (!alive) return
            const source = typeof item.source === 'function' ? item.source(mark) : item.source
            await annotate({ name: file.name, sha256, ...source, ...mark, text })
            if (item.draft.trim() === text && item.mark === mark) {
              item.draft = ''
              item.mark = undefined
              note.value = ''
            }
            if (alive) notice(sha256 ? 'Note added to this version.' : 'Note added without a file hash.')
          } catch {
            if (alive) notice('Could not add this note. Review the file and try again.')
          } finally {
            saving = pending = false
            if (alive) {
              save.textContent = 'Add note'
              refresh()
            }
          }
        },
        'primary',
      )
      const controls = el('div', 'bar')
      controls.append(save, clear, point)
      const marker = el('canvas', 'marker')
      function refresh() {
        if (!alive) return
        const mark = item.mark
        clear.hidden = !mark
        save.disabled = !ready || !item.draft.trim() || pending
        point.textContent = [
          mark?.target,
          mark?.x != null ? 'X ' + pct(mark.x) + ' · Y ' + pct(mark.y) : '',
          mark?.time != null ? clock(mark.time) : '',
        ]
          .filter(Boolean)
          .join(' · ')
        if (web) {
          for (const block of asset.children) block.setAttribute('aria-pressed',String(block.dataset.target === mark?.target))
          return
        }
        if (!marker.isConnected) return
        const rect = asset.getBoundingClientRect()
        marker.width = Math.max(1, Math.round(rect.width))
        marker.height = Math.max(1, Math.round(rect.height))
        if (mark?.x == null) return
        const ctx = marker.getContext('2d')
        ctx.beginPath()
        ctx.arc(mark.x * marker.width, mark.y * marker.height, 8, 0, Math.PI * 2)
        ctx.lineWidth = 5
        ctx.strokeStyle = '#111824'
        ctx.stroke()
        ctx.lineWidth = 2
        ctx.strokeStyle = '#86ede1'
        ctx.stroke()
      }
      function markTime() {
        player?.pause()
        if (player && Number.isFinite(player.currentTime) && item.mark?.time == null)
          item.mark = { ...item.mark, time: player.currentTime }
        refresh()
      }
      function locate(x, y) {
        if (!ready) return
        item.mark = { x: clamp(x), y: clamp(y) }
        markTime()
      }
      if (web) {
        meta.textContent = 'Static text · Select a block for feedback. Page styles, scripts, links and embedded media are inactive.'
        item.blocks.forEach(({kind: tag, text}, i) => {
          const target = 'HTML block '+(i+1)+' · '+tag
          const block = button(text, () => { item.mark = { target }; refresh() }, 'block')
          block.dataset.target = target
          block.dataset.tag = tag
          block.title = target
          asset.append(block)
        })
        card.append(asset)
        asset.scrollTop = item.position
        ready = true
      } else if (kind !== 'audio') {
        const surface = el('div', 'surface')
        const visual = button(
          '',
          (e) => {
            const rect = asset.getBoundingClientRect()
            if (!rect.width || !rect.height) return
            if (!e.detail) locate(item.mark?.x ?? 0.5, item.mark?.y ?? 0.5)
            else locate((e.clientX - rect.left) / rect.width, (e.clientY - rect.top) / rect.height)
          },
          'visual',
        )
        label(visual, 'Mark position on ' + name + '. Arrow keys move the mark.')
        visual.addEventListener('keydown', (e) => {
          const dx = Number(e.key === 'ArrowRight') - Number(e.key === 'ArrowLeft')
          const dy = Number(e.key === 'ArrowDown') - Number(e.key === 'ArrowUp')
          if (!dx && !dy) return
          e.preventDefault()
          const step = e.shiftKey ? 0.1 : 0.01
          locate((item.mark?.x ?? 0.5) + dx * step, (item.mark?.y ?? 0.5) + dy * step)
        })
        asset.draggable = false
        visual.append(asset, marker)
        surface.append(visual)
        card.append(surface)
        if (typeof ResizeObserver !== 'undefined') {
          resize = new ResizeObserver(refresh)
          resize.observe(asset)
        }
      }
      if (player) {
        player.preload = 'metadata'
        player.playsInline = true
        player.disableRemotePlayback = true
        player.disablePictureInPicture = true
        playback(
          player,
          item,
          card,
          meta,
          () => alive,
          () => {
            ready = true
            refresh()
          },
          () => {
            item.mark = undefined
            markTime()
          },
        )
      } else if (!web) {
        asset.alt = file.name
        asset.addEventListener('load', () => {
          if (!alive) return
          ready = true
          meta.textContent =
            asset.naturalWidth + ' × ' + asset.naturalHeight + ' px · Click to mark, or use arrow keys.'
          refresh()
        })
      }
      asset.addEventListener('error', () => {
        if (!alive) return
        ready = false
        meta.textContent = 'Could not display this file. Check the format and local codec support.'
        refresh()
      })
      card.append(note, controls)
      if (file.size > MAX_HASH || !window.crypto?.subtle)
        card.append(
          el('small', 'hint', 'File hash unavailable. Notes identify this version by name only.'),
        )
      refresh()
      if (!web) asset.src = url(item)
    }

    function playback(player, item, card, meta, alive, ready, pin) {
      const controls = el('div', 'bar'),
        time = el('span', 'clock')
      const seek = label(el('input', 'seek'), 'Seek ' + item.file.name)
      seek.type = 'range'
      seek.min = '0'
      seek.step = '0.001'
      seek.value = '0'
      seek.disabled = true
      const play = button('Play', async () => {
        if (!player.paused) return player.pause()
        if (document.hidden) return
        pause()
        try {
          await player.play()
        } catch {
          if (alive() && player.error) notice('Cannot play this file in this browser.')
        }
      })
      const mute = button('Mute', () => {
        player.muted = !player.muted
        mute.textContent = player.muted ? 'Unmute' : 'Mute'
      })
      const mark = button('Mark time', pin)
      mark.disabled = true
      controls.append(play, mute, mark, time)
      const audio = item.kind === 'audio'
      const wave = el('canvas', 'wave'),
        info = el('small', 'hint')
      wave.width = 1024
      wave.height = 136
      wave.hidden = true
      wave.setAttribute('aria-hidden', 'true')
      if (audio) card.append(player, wave, info)
      card.append(seek, controls)
      function status() {
        if (!alive()) return
        play.textContent = player.paused ? 'Play' : 'Pause'
        const position = player.currentTime
        seek.value = String(position)
        time.textContent = clock(position) + (seek.disabled ? '' : ' / ' + clock(player.duration))
        seek.setAttribute('aria-valuetext', time.textContent)
        if (wave.hidden || !item.bins) return
        const ctx = wave.getContext('2d')
        ctx.clearRect(0, 0, wave.width, wave.height)
        for (let i = 0; i < item.bins.length; i++) {
          const h = Math.min(1, item.bins[i]) * 66
          ctx.fillStyle = i / item.bins.length < position / player.duration ? '#86ede1' : '#7892b5'
          ctx.fillRect(2 * i, 68 - h, 1, Math.max(1, 2 * h))
        }
      }
      async function overview() {
        if (
          !window.OfflineAudioContext ||
          item.file.size > 8 * MB ||
          seek.disabled ||
          player.duration > 180
        ) {
          info.textContent = 'Waveform unavailable. Supported clips must fit 8 MiB and 3 minutes.'
          return
        }
        info.textContent = 'Preparing waveform…'
        // A disposed card must not start a decoder after a rapid version change.
        if (!item.bins) {
          waveQueue = waveQueue
            .then(async () => {
              if (alive() && !item.bins) item.bins = await waveform(item.file, alive)
            })
            .catch(() => {
              /* Keep native playback if overview decoding fails. */
            })
          await waveQueue
        }
        if (!alive()) return
        wave.hidden = !item.bins
        info.textContent = item.bins
          ? 'Peak overview · Click to seek, or use the slider.'
          : 'Waveform unavailable for this clip.'
        status()
      }
      function duration() {
        if (!alive()) return
        seek.disabled = !Number.isFinite(player.duration) || player.duration <= 0
        if (!seek.disabled) seek.max = String(player.duration)
        status()
      }
      player.addEventListener('loadedmetadata', () => {
        if (!alive()) return
        duration()
        if (item.position && !seek.disabled)
          player.currentTime = Math.min(item.position, player.duration)
        mark.disabled = false
        meta.textContent = audio
          ? 'Audio · Mark a time to keep it while listening.'
          : (player.videoWidth ? player.videoWidth + ' × ' + player.videoHeight + ' px · ' : '') +
            'Click to mark position and time, or use arrow keys.'
        ready()
        if (audio) overview()
      })
      player.addEventListener('durationchange', duration)
      player.addEventListener('timeupdate', status)
      player.addEventListener('pause', status)
      player.addEventListener('play', () => {
        if (!alive() || document.hidden) player.pause()
        else status()
      })
      seek.addEventListener('input', () => {
        if (!seek.disabled) player.currentTime = Number(seek.value)
        status()
      })
      wave.addEventListener('click', (e) => {
        const rect = wave.getBoundingClientRect()
        if (!seek.disabled && rect.width)
          player.currentTime = clamp((e.clientX - rect.left) / rect.width) * player.duration
        status()
      })
    }

    function destroy() {
      if (dead) return
      dead = true
      document.removeEventListener('visibilitychange', visibility)
      window.removeEventListener('pagehide', pause)
      clearViews()
      files.forEach(release)
      files.length = 0
      current = other = undefined
      root.remove()
    }
    render()
    return { open, pause, destroy }
  }
  window.mediaReview = Object.freeze({ mount })
})()

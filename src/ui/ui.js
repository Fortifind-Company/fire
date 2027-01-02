// Motion for pages made with `import "ui"`, and what connects an app's buttons to its Fire code.
(() => {
  const root = document.documentElement
  const less = matchMedia("(prefers-reduced-motion: reduce)")
  const moves = () => root.dataset.motion !== "off" && !less.matches
  let ease = "ease", time = 650, accent = "", ink = ""

  // Reads what the theme says. Parts wait out of sight for their entrance only while this class is there.
  const feel = () => {
    root.classList.toggle("moves", moves())
    const style = getComputedStyle(root), read = name => style.getPropertyValue(name).trim()
    ease = read("--ease") || "ease"
    time = parseFloat(read("--time")) || 650
    accent = read("--accent-color")
    ink = read("--ink")
  }
  root.classList.toggle("moves", moves())
  less.addEventListener("change", feel)

  // ---- light or dark, for pages with both ----

  const night = matchMedia("(prefers-color-scheme: dark)")
  const usual = () => night.matches ? "dark" : "light"
  const kept = () => { try { return localStorage.getItem("fire-look") } catch { return null } }
  // This runs before anything is drawn, so nobody sees the other look first.
  if (kept() === "dark" || kept() === "light") root.dataset.look = kept()
  const redraw = []
  const looked = box => {
    for (const el of box.querySelectorAll("[data-look-button]")) el.setAttribute("aria-pressed", (root.dataset.look ?? usual()) === "dark")
  }
  const newLook = () => {
    looked(document)
    feel()
    for (const draw of redraw) draw()
  }
  const turn = () => {
    const look = (root.dataset.look ?? usual()) === "dark" ? "light" : "dark"
    // Whoever is back at what the computer says goes on following it.
    if (look === usual()) delete root.dataset.look
    else root.dataset.look = look
    try { look === usual() ? localStorage.removeItem("fire-look") : localStorage.setItem("fire-look", look) } catch {}
    newLook()
  }
  night.addEventListener("change", newLook)

  const play = (el, frames, ms = time, delay = 0, part) =>
    moves() ? el.animate(frames, { duration: ms, delay, easing: ease, fill: "backwards", pseudoElement: part }) : null

  // ---- entrances ----

  const starts = { up: { translate: "0 38px" }, left: { translate: "-46px 0" }, right: { translate: "46px 0" }, grow: { scale: ".88" }, fade: {} }
  const show = (el, delay) => {
    entrance.unobserve(el)
    if ("count" in el.dataset) count(el, 0, el.textContent)
    if (!("reveal" in el.dataset) || "seen" in el.dataset) return
    el.dataset.seen = ""
    const start = starts[el.dataset.reveal]
    if (start) play(el, [{ opacity: 0, ...start }, { opacity: 1, translate: "0", scale: "1" }], time, delay)
  }
  const entrance = new IntersectionObserver(all => {
    let turn = 0
    for (const e of all) if (e.isIntersecting) show(e.target, Math.min(turn++, 9) * 75)
  }, { rootMargin: "0px 0px -5% 0px" })
  const watch = box => {
    for (const el of box.querySelectorAll("[data-reveal]:not([data-seen]), [data-count]")) if (!goals.has(el)) entrance.observe(el)
  }

  // ---- numbers that count ----

  const goals = new WeakMap()
  const number = /-?\d[\d,]*(?:\.(\d+))?/
  const count = (el, from, text) => {
    goals.set(el, text)
    const found = text.match(number)
    if (!found || !moves()) return void (el.textContent = text)
    const to = parseFloat(found[0].replaceAll(",", "")), digits = (found[1] || "").length
    const form = new Intl.NumberFormat("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: found[0].includes(",") })
    const began = performance.now(), ms = from ? 450 : 1200
    const step = now => {
      if (goals.get(el) !== text) return
      const part = Math.min(1, Math.max(0, now - began) / ms)
      const at = from + (to - from) * (1 - (1 - part) ** 4)
      el.textContent = part < 1 ? text.replace(found[0], () => form.format(at)) : text
      if (part < 1) requestAnimationFrame(step)
    }
    step(began)
  }

  // ---- mouse and touch ----

  const place = (el, e) => {
    const box = el.getBoundingClientRect(), x = e.clientX - box.left, y = e.clientY - box.top
    el.style.setProperty("--mx", x + "px")
    el.style.setProperty("--my", y + "px")
    return [x / box.width, y / box.height]
  }
  let hot = null
  document.addEventListener("pointermove", e => {
    const el = e.pointerType === "mouse" && moves() ? e.target.closest?.("[data-hover=tilt], [data-hover=glow]") : null
    if (hot && hot !== el) for (const name of ["--rx", "--ry"]) hot.style.removeProperty(name)
    hot = el
    if (!el) return
    const [x, y] = place(el, e)
    if (el.dataset.hover === "tilt") {
      el.style.setProperty("--rx", (.5 - y) * 9 + "deg")
      el.style.setProperty("--ry", (x - .5) * 9 + "deg")
    }
  }, { passive: true })
  document.addEventListener("pointerdown", e => {
    const el = e.target.closest?.(".button, .pick")
    if (!el || el.ariaDisabled === "true") return
    place(el, e)
    play(el, [{ opacity: .42 }, { opacity: 0 }], 520, 0, "::after")
  }, { passive: true })

  const scrolled = () => {
    root.classList.toggle("scrolled", scrollY > 8)
    // The last parts of a page may never get far enough into view.
    if (scrollY + innerHeight >= root.scrollHeight - 4) for (const el of document.querySelectorAll("[data-reveal]:not([data-seen])")) show(el, 0)
  }

  // ---- embers and stars behind the page ----

  const sky = canvas => {
    const pen = canvas.getContext("2d"), embers = canvas.dataset.sky === "embers"
    let width = 0, height = 0, dots = [], last = 0
    const make = () => ({ x: Math.random() * width, y: Math.random() * height, size: .6 + Math.random() ** 3 * (embers ? 2.6 : 1.7), speed: .3 + Math.random(), turn: Math.random() * 7 })
    const fit = () => {
      // A phone changes the height while scrolling. That is no reason to start again.
      if (innerWidth === width) return
      const sharp = Math.min(devicePixelRatio, 1.5)
      width = canvas.clientWidth
      height = canvas.clientHeight
      canvas.width = width * sharp
      canvas.height = height * sharp
      pen.scale(sharp, sharp)
      dots = Array.from({ length: Math.min(width * height / (embers ? 15000 : 6500), embers ? 90 : 230) }, make)
      if (!moves()) draw(0)
    }
    const dot = (x, y, size, alpha) => {
      pen.globalAlpha = alpha
      pen.beginPath()
      pen.arc(x, y, size, 0, 7)
      pen.fill()
    }
    const draw = now => {
      const step = Math.min(now - last, 60) / 1000
      last = now
      pen.clearRect(0, 0, width, height)
      pen.fillStyle = embers ? accent : ink
      for (const d of dots) {
        if (embers) {
          d.y -= d.speed * 34 * step
          d.x += Math.sin(now / 900 + d.turn) * 14 * step
          if (d.y < -8) Object.assign(d, make(), { y: height + 8 })
          const life = Math.min(1, d.y / height * 1.3) * (.65 + .35 * Math.sin(now / 170 * d.speed + d.turn))
          dot(d.x, d.y, d.size * 3.4, life * .13)
          dot(d.x, d.y, d.size, life * .9)
        } else {
          const y = (((d.y - scrollY * d.speed * .12) % height) + height) % height
          dot(d.x, y, d.size, .3 + .45 * (1 + Math.sin(now / 1400 * d.speed + d.turn)) / 2)
        }
      }
      if (moves()) requestAnimationFrame(draw)
    }
    addEventListener("resize", fit)
    redraw.push(() => moves() || draw(0))
    fit()
    if (moves()) requestAnimationFrame(draw)
  }

  // ---- changing the page to what the app shows now ----

  const name = n => n.dataset?.key
  const leaving = new WeakSet()
  const like = n => n.nodeType === 1 ? [n.nodeName, n.className, n.getAttribute("name"), n.id].join() : "#" + n.nodeType
  const own = new Set(["data-seen", "open"])

  // A new picture takes the place of the old one once it is there, and the old one fades.
  const swap = (a, src) => {
    if (a.nextSibling?.isGhost) a.nextSibling.remove()
    if (moves() && a.complete && a.offsetWidth && !src.startsWith("data:")) {
      const ghost = a.cloneNode()
      ghost.isGhost = true
      ghost.alt = ""
      leaving.add(ghost)
      Object.assign(ghost.style, { position: "absolute", left: a.offsetLeft + "px", top: a.offsetTop + "px", width: a.offsetWidth + "px", height: a.offsetHeight + "px", margin: 0, pointerEvents: "none", transformOrigin: "var(--mx, 50%) var(--my, 50%)" })
      a.after(ghost)
      a.src = src
      a.decode().catch(() => {}).then(() => ghost.animate([{ opacity: 1 }, { opacity: 0, scale: 1.18 }], { duration: time * .8, easing: "ease-out", fill: "forwards" }).onfinish = () => ghost.remove())
    } else a.src = src
  }

  const set = (a, b) => {
    const isLong = a.nodeName === "TEXTAREA", was = isLong ? a.defaultValue : a.getAttribute("value")
    if (a.nodeName === "IMG" && a.getAttribute("src") !== b.getAttribute("src")) swap(a, b.getAttribute("src"))
    for (const { name, value } of b.attributes) if (a.getAttribute(name) !== value) a.setAttribute(name, value)
    for (const { name } of [...a.attributes]) if (!b.hasAttribute(name) && !own.has(name)) a.removeAttribute(name)
    if (a.nodeName === "INPUT" || isLong) {
      const now = isLong ? b.defaultValue : b.getAttribute("value"), sends = "do" in a.dataset
      if (a.type === "checkbox") { if (sends || a.defaultChecked !== b.defaultChecked) a.checked = b.hasAttribute("checked") }
      else if (now !== was && now !== null && now !== a.sent && !(a === document.activeElement && sends && a.value !== a.sent)) a.value = now
    }
    if (a.nodeName === "OPTION" && a.selected !== b.hasAttribute("selected") && b.hasAttribute("selected")) a.selected = true
  }

  const change = (a, b) => {
    if (a.nodeType !== 1) return void (a.data !== b.data && (a.data = b.data))
    set(a, b)
    if ("count" in b.dataset) {
      const old = goals.get(a) ?? a.textContent
      if (old !== b.textContent) count(a, parseFloat((old.match(number) || ["0"])[0].replaceAll(",", "")), b.textContent)
    } else fill(a, b)
  }

  const fill = (a, b) => {
    const old = [...a.childNodes].filter(n => !leaving.has(n)), next = [...b.childNodes]
    const pairs = new Map(), free = new Set(old)
    const pair = (n, test) => {
      if (pairs.has(n)) return
      for (const o of free) if (test(o)) { free.delete(o); pairs.set(n, o); return }
    }
    for (const n of next) if (name(n)) pair(n, o => name(o) === name(n) && o.nodeName === n.nodeName)
    for (const n of next) if (!name(n)) pair(n, o => !name(o) && like(o) === like(n))
    for (const n of next) if (!name(n)) pair(n, o => !name(o) && o.nodeName === n.nodeName && o.nodeName !== "FORM" && o.nodeName !== "LABEL")
    // Those that go keep their place while they fade.
    const gone = [...free].map(n => name(n) && moves() ? [n, n.offsetLeft, n.offsetTop, n.offsetWidth, n.offsetHeight] : [n])
    for (const [n, left, top, width, height] of gone) {
      if (width === undefined) { n.remove(); continue }
      leaving.add(n)
      n.inert = true
      Object.assign(n.style, { position: "absolute", margin: 0, left: left + "px", top: top + "px", width: width + "px", height: height + "px" })
      n.animate([{ opacity: 1 }, { opacity: 0, scale: .94 }], { duration: 200, easing: "ease-out", fill: "forwards" }).onfinish = () => n.remove()
    }
    let after = null
    for (const n of next) {
      const o = pairs.get(n)
      if (o) change(o, n)
      const node = o ?? n
      let spot = after ? after.nextSibling : a.firstChild
      while (spot && leaving.has(spot)) spot = spot.nextSibling
      if (spot !== node) o && a.moveBefore ? a.moveBefore(node, spot) : a.insertBefore(node, spot)
      if (!o && node.nodeType === 1 && !("reveal" in node.dataset)) play(node, [{ opacity: 0, ...(name(node) && { translate: "0 16px", scale: .97 }) }, { opacity: 1, translate: "0", scale: 1 }], time * .7)
      after = node
    }
  }

  // Items with a key glide from their old place to their new one.
  const glides = new WeakMap()
  const glide = (box, work) => {
    const before = new Map()
    if (moves()) for (const el of box.querySelectorAll("[data-key]")) before.set(el, el.getBoundingClientRect())
    for (const el of before.keys()) glides.get(el)?.cancel()
    work()
    const moved = new Set()
    for (const [el, from] of before) {
      if (!el.isConnected || leaving.has(el) || moved.has(el.parentElement?.closest("[data-key]"))) continue
      const to = el.getBoundingClientRect(), x = from.left - to.left, y = from.top - to.top
      if (Math.abs(x) + Math.abs(y) < 1) continue
      moved.add(el)
      glides.set(el, play(el, [{ translate: `${x}px ${y}px` }, { translate: "0" }]))
    }
  }

  // Things that depend on the browser: which link is this page, and which fields want numbers.
  const prepare = box => {
    looked(box)
    for (const a of box.querySelectorAll(".links a, .top a")) if (a.pathname === location.pathname && !a.hash && !a.classList.contains("brand")) a.setAttribute("aria-current", "page")
    for (const form of box.querySelectorAll("form[data-do]")) {
      const { holder, key } = open(form.dataset.do), target = holder[key]
      for (const el of form.querySelectorAll("input[name]:not([type])")) {
        if (typeof (isStruct(target) ? target[el.name] : target) !== "number") continue
        el.setAttribute("type", "number")
        el.setAttribute("step", new RegExp(`"${el.name}":-?\\d+[.e]|^\\{"\\w+":-?\\d+[.e]`).test(form.dataset.do) ? "any" : "1")
      }
    }
  }

  // ---- messages to the app ----

  // Large whole numbers keep all their digits.
  const read = text => JSON.parse(text, (_, value, at) =>
    typeof value === "number" && at?.source && !Number.isSafeInteger(value) && JSON.rawJSON ? JSON.rawJSON(at.source) : value)

  // A message, and where its last value is.
  const open = text => {
    const box = [read(text)], whole = box[0]
    const names = whole && typeof whole === "object" ? Object.keys(whole) : []
    if (names.length !== 1 || !/^[A-Z]/.test(names[0])) return { box, holder: box, key: 0 }
    const inner = whole[names[0]]
    return Array.isArray(inner) && inner.length ? { box, holder: inner, key: inner.length - 1 } : { box, holder: whole, key: names[0] }
  }
  const isStruct = v => v !== null && typeof v === "object" && !Array.isArray(v) && !JSON.isRawJSON?.(v)

  const value = (old, el) => {
    // A tick can also just say that something was clicked: `Msg.Toggle(id)` keeps its number.
    if (el.type === "checkbox") return typeof old === "boolean" ? el.checked : old
    if (typeof old === "number") return String(el.value).trim() === "" || isNaN(el.value) ? old : Number(el.value)
    return old === null && el.value === "" ? null : el.value
  }

  // The message with what is in the fields.
  const written = (text, fields) => {
    const { box, holder, key } = open(text), target = holder[key]
    if (isStruct(target)) {
      for (const el of fields) {
        if (el.name in target) target[el.name] = value(target[el.name], el)
        else console.error(`the message has no field "${el.name}"`)
      }
    } else if (fields.length) holder[key] = value(target, fields[0])
    return JSON.stringify(box[0])
  }

  let app, toast, hide, timers = [], keys = []
  const say = (text, ms = 6000) => {
    toast.textContent = text
    toast.classList.add("on")
    clearTimeout(hide)
    hide = setTimeout(() => toast.classList.remove("on"), ms)
  }

  const copy = async el => {
    try {
      await navigator.clipboard.writeText(el.dataset.copy)
    } catch {
      return say("This browser doesn't allow copying here. You can select the text instead.")
    }
    say("Copied", 1800)
    el.dataset.copied = ""
    clearTimeout(el.done)
    el.done = setTimeout(() => delete el.dataset.copied, 1800)
  }

  const waiting = []
  let busy = false, offline = false
  const send = (body, from, kind) => {
    if (!app || !("live" in app.dataset)) return
    if (kind === "timer" && (busy || waiting.length)) return
    const last = waiting.at(-1)
    // Only the newest value of a field matters.
    if (kind === "field" && last?.from === from) last.body = body
    else waiting.push({ body, from, kind })
    next()
  }
  const next = async () => {
    if (busy || !waiting.length) return
    busy = true
    const { body, from, kind } = waiting.shift()
    const slow = setTimeout(() => app.setAttribute("aria-busy", "true"), 200)
    try {
      const answer = await fetch(location.href, { method: "POST", headers: { "x-fire": "1", "content-type": "application/json" }, body })
      if (answer.status === 409) return location.reload()
      if (!answer.ok) throw answer.status === 422 ? `That doesn't fit: ${await answer.text()}` : "Something went wrong in the app. Nothing was changed."
      if (kind === "form") from.reset()
      if (offline) toast.classList.remove("on")
      offline = false
      update(await answer.json())
    } catch (e) {
      const lost = typeof e !== "string"
      if (from?.type === "checkbox") from.checked = from.defaultChecked
      if (!lost || !offline) say(lost ? "The app doesn't answer. What you wrote is still here, so you can try again." : e)
      offline = lost
    } finally {
      if (kind === "form") from.sending = false
      clearTimeout(slow)
      app.removeAttribute("aria-busy")
      busy = false
      next()
    }
  }

  const update = page => {
    const box = document.createElement("template")
    box.innerHTML = page.html
    prepare(box.content)
    document.title = page.title
    const look = document.getElementById("look")
    if (look.textContent !== page.look || root.dataset.motion !== page.motion) {
      look.textContent = page.look
      root.dataset.motion = page.motion
      feel()
    }
    // Where to go on with the keyboard if the button that was used is gone.
    const had = document.activeElement, item = had?.closest?.("[data-key]")
    const tools = box => [...box.querySelectorAll("button, input, select, textarea, a")]
    const rank = item ? tools(item).indexOf(had) : 0
    const near = [item?.nextElementSibling, item?.previousElementSibling, item?.parentElement?.closest("section, main"), document.getElementById("main")]
    glide(app, () => fill(app, box.content))
    if (had && had !== document.body && !(had.isConnected && !had.closest("[inert]"))) {
      const place = near.find(el => el?.isConnected && !leaving.has(el))
      const target = place?.matches("[data-key]") ? tools(place)[rank] ?? tools(place)[0] ?? place : place
      if (target && target.tabIndex < 0) target.tabIndex = -1
      target?.focus({ preventScroll: true })
    }
    watch(app)
    scrolled()
    plan(page.timers, page.keys)
  }

  let planned = ""
  const plan = (newTimers, newKeys) => {
    if (planned === newTimers + newKeys) return
    planned = newTimers + newKeys
    timers.forEach(clearInterval)
    timers = JSON.parse(newTimers).map(([ms, message]) => setInterval(() => document.hidden || send(JSON.stringify(message), null, "timer"), Math.max(ms, 16)))
    keys = JSON.parse(newKeys)
  }

  document.addEventListener("click", e => {
    const el = e.target.closest?.("button, a")
    if (!el) return
    if (el.ariaDisabled === "true") return e.preventDefault()
    if ("copy" in el.dataset) return copy(el)
    if ("lookButton" in el.dataset) return turn()
    if (el.nodeName !== "BUTTON" || !("do" in el.dataset)) return
    if (!("pick" in el.dataset)) return send(el.dataset.do, el)
    // A click with the keyboard has no place, so it means the middle.
    const box = el.getBoundingClientRect(), [x, y] = e.detail ? [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height] : [.5, .5]
    send(written(el.dataset.do, [{ name: "x", value: x }, { name: "y", value: y }]), el)
  })
  document.addEventListener("submit", e => {
    const form = e.target
    if (!("do" in form.dataset)) return
    e.preventDefault()
    if (form.sending || e.submitter?.ariaDisabled === "true") return
    form.sending = true
    send(written(form.dataset.do, [...form.elements].filter(el => el.name && !("do" in el.dataset))), form, "form")
  })
  document.addEventListener("input", e => {
    const el = e.target
    if (!el.dataset || !("do" in el.dataset)) return
    el.sent = el.value
    send(written(el.dataset.do, [{ name: el.name, type: el.type, value: el.value, checked: el.checked }]), el, "field")
  })
  document.addEventListener("keydown", e => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.target.closest?.("input:not([type=checkbox]), textarea, select")) return
    if ((e.key === " " || e.key === "Enter") && e.target.closest?.("button, a, summary, input")) return
    const found = keys.find(([key]) => key === e.key)
    if (!found) return
    e.preventDefault()
    send(JSON.stringify(found[1]))
  })

  // A page's own script can send messages too.
  window.fire = { send: message => send(JSON.stringify(message)) }

  document.addEventListener("DOMContentLoaded", () => {
    feel()
    app = document.getElementById("app")
    toast = document.body.appendChild(document.createElement("div"))
    toast.className = "toast"
    toast.setAttribute("role", "status")
    prepare(app)
    watch(document)
    document.querySelectorAll("[data-sky]").forEach(sky)
    addEventListener("scroll", scrolled, { passive: true })
    scrolled()
    if ("live" in app.dataset) plan(app.dataset.timers, app.dataset.keys)
  })
})()

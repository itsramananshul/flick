(() => {
  const one = (s, root = document) => root.querySelector(s),
    all = (s, root = document) => [...root.querySelectorAll(s)];
  const scenes = all(".scene"),
    active = new Set(),
    timers = new Map();
  let frozen = false;
  document.body.classList.add("enhanced");
  // Scale the same quadratic arc used by the desktop cursor to each stage.
  function flick(stage, from, to) {
    if (reduced.matches || frozen || !stage.offsetWidth) return;
    stage.querySelector(":scope > .flight")?.remove();
    const w = stage.clientWidth,
      h = stage.clientHeight;
    const x = w * from[0],
      y = h * from[1],
      dx = w * to[0] - x,
      dy = h * to[1] - y;
    const distance = Math.hypot(dx, dy),
      bend = Math.min(0.14, 70 / (distance || 1)) * (dx >= 0 ? 1 : -1);
    const d =
      "M " +
      x +
      " " +
      y +
      " Q " +
      (x + dx / 2 + dy * bend) +
      " " +
      (y + dy / 2 - dx * bend) +
      " " +
      (x + dx) +
      " " +
      (y + dy);
    const layer = document.createElement("div");
    layer.className = "flight";
    layer.setAttribute("aria-hidden", "true");
    layer.style.setProperty("--duration", "0.56s");
    layer.innerHTML =
      '<svg><path pathLength="1" d="' +
      d +
      '"/></svg><img src="assets/sail.svg" alt="">';
    one("img", layer).style.offsetPath = 'path("' + d + '")';
    stage.append(layer);
    const gust = document.createElement("div");
    gust.className = "gust";
    gust.setAttribute("aria-hidden", "true");
    for (let i = 0; i < 38; i++) {
      const u = i / 38;
      const dot = document.createElement("i");
      dot.style.cssText =
        "--x:" +
        (x + dx * u + 2 * u * (1 - u) * dy * bend) +
        "px;--y:" +
        (y + dy * u - 2 * u * (1 - u) * dx * bend) +
        "px;--lag:" +
        0.5 * u +
        "s;--rise:" +
        (i % 2 ? 1 : -1) * (12 + (i % 7) * 7) +
        "px";
      gust.append(dot);
    }
    layer.append(gust);
    layer.addEventListener("animationend", (e) => {
      if (e.animationName === "travelMark") layer.remove();
    });
  }
  function guests(count) {
    const icons = one(".attendees");
    icons.replaceChildren();
    for (let i = 0; i < count; i++) {
      const icon = document.createElement("i");
      icon.style.animationDelay = i * 0.035 + "s";
      icons.append(icon);
    }
  }
  guests(12);
  for (let i = 0; i < 110; i++) {
    const dot = document.createElement("i");
    dot.style.setProperty(
      "--h",
      12 + Math.abs(Math.sin(i * 0.23) * Math.cos(i * 0.07)) * 79 + "%",
    );
    dot.style.setProperty("--lag", -i * 0.13 + "s");
    one(".soundfield").append(dot);
  }

  const observer = new IntersectionObserver((entries) => {
    for (const e of entries) {
      const section = e.target;
      section.classList.toggle("live", e.isIntersecting);
      if (e.isIntersecting) {
        active.add(section);
      } else {
        active.delete(section);
        if (section.id === "askmore") quiet();
      }
    }
  });
  for (const scene of scenes) observer.observe(scene);
  // Trigger the flight only once the landing point can actually be seen.
  const arrivals = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        // IntersectionObserver can also notify when just the first pixel enters.
        if (!e.isIntersecting || e.intersectionRatio < 0.53) continue;
        const section = e.target.closest(".scene");
        if (frozen) continue;
        arrivals.unobserve(e.target);
        section.classList.add("arrived");
        if (section.id === "interrupt")
          speak(section, "Plan dinner for twelve", "Working · Dinner plans");
        if (section.id === "link") speak(section, "Add 47 and 38", "Done · 85");
        const target = e.target;
        if (section.id === "home") flick(target, [0.88, 0.5], [0.44, 0.04]);
        else if (section.id === "compare")
          flick(target, [0.02, 0.95], [0.96, 0.91]);
        else flick(target, [0.025, 0.54], [0.91, 0.31]);
      }
    },
    { rootMargin: "-5% 0px -5% 0px", threshold: 0.53 },
  );
  for (const scene of scenes) {
    if (scene.id === "hands") continue;
    const target =
      scene.id === "home"
        ? scene
        : one(
            ".marks,.surface,.theater,.object,.stage,.preview,.outbox,.pair,.devices2,.repo,.build",
            scene,
          ) || one("h2", scene);
    target.classList.add("flightstage");
    arrivals.observe(target);
  }
  const movie = one(".theater video"),
    play = one(".theater button");
  // The film plays by itself, silently, whenever it is on screen. One click adds the sound.
  let rolling = !reduced.matches,
    onScreen = false;
  movie.controls = false;
  movie.muted = true;
  function label(text) {
    one("span", play).textContent = text;
    play.hidden = false;
  }
  async function roll() {
    if (frozen || !onScreen || !rolling) return;
    try {
      await movie.play();
    } catch (error) {
      // Some phones refuse to start a film by themselves, for example to save power.
      if (error.name === "NotAllowedError") label("Play with sound");
    }
  }
  label(rolling ? "Sound on" : "Play with sound");
  play.onclick = () => {
    movie.muted = false;
    movie.controls = true;
    movie.currentTime = 0;
    rolling = true;
    play.hidden = true;
    movie.play().catch(() => label("Play with sound"));
  };
  movie.addEventListener("click", () => {
    if (!movie.controls) play.click();
  });
  new IntersectionObserver(
    ([e]) => {
      if (e.intersectionRatio >= 0.35 && !onScreen) {
        onScreen = true;
        roll();
      } else if (!e.isIntersecting && onScreen) {
        // Someone who paused the film finds it paused when they come back.
        rolling = !movie.paused;
        onScreen = false;
        movie.pause();
      }
    },
    { threshold: [0, 0.35] },
  ).observe(movie);
  function later(scene, ms, fn, key = scene) {
    timers.set(key, { scene, ms, fn });
  }
  let last = performance.now();
  setInterval(() => {
    const now = performance.now(),
      delta = Math.min(100, now - last);
    last = now;
    if (frozen || document.hidden || reduced.matches) return;
    for (const [key, job] of timers) {
      if (active.has(job.scene) && (job.ms -= delta) <= 0) {
        timers.delete(key);
        job.fn();
      }
    }
  }, 50);
  function choose(selector, callback, initial = 0) {
    const buttons = all(selector + " button");
    function select(i, manual = false) {
      buttons.forEach((b, n) => b.setAttribute("aria-pressed", i === n));
      callback(i, buttons[i], manual);
    }
    buttons.forEach((b, i) =>
      b.addEventListener("click", () => select(i, true)),
    );
    if (initial >= 0) select(initial);
    return select;
  }
  function replay(el) {
    for (const anim of el.getAnimations({ subtree: true })) {
      anim.currentTime = 0;
    }
  }
  for (const wave of all(".voice")) {
    for (let i = 0; i < 14; i++) {
      const bar = document.createElement("i");
      bar.style.setProperty("--h", 4 + 19 * Math.sin(i * 2.4) ** 2 + "px");
      bar.style.setProperty("--lag", -i * 0.09 + "s");
      wave.append(bar);
    }
  }
  function speak(scene, text, after) {
    const label = one(".island span", scene);
    scene.classList.add("talking");
    label.textContent = text;
    const finish = () => {
      scene.classList.remove("talking");
      if (after) label.textContent = after;
    };
    if (reduced.matches) finish();
    else later(scene, 1900, finish, label);
  }
  // Tapping or focusing a provider reveals its connection method.
  const mark = choose(
    ".marks",
    (i, b) => (one("#providers output").textContent = b.dataset.tip),
  );
  all(".marks button").forEach((b, i) => {
    b.onpointerenter = () => mark(i);
    b.onfocus = () => mark(i);
  });
  // Desktop progress follows scroll. Phones advance automatically until a step is chosen.
  const how = $("how"),
    mobile = matchMedia("(max-width:760px), (max-height:620px)");
  const step = choose(
    "#how .seg",
    (i, b, manual) => {
      how.dataset.step = i;
      if (manual && i !== 2) flick(one(".surface"), [0.08, 0.85], [0.82, 0.28]);
      one("h2", how).textContent = [
        "Say what you need.",
        "Flick finds the fields.",
        "It clicks and types.",
        "It checks the result.",
      ][i];
      speak(
        how,
        [
          "Fill in Sam and Rome",
          "Looking for Name and City",
          "Adding Sam to your contacts",
          "Done · Sam, Rome",
        ][i],
      );
      timers.delete(how);
      if (!manual && mobile.matches && i < 3)
        later(how, 2600, () => step(i + 1));
    },
    reduced.matches ? 3 : 0,
  );
  let scrollStep = -1;
  function track() {
    if (frozen || reduced.matches || mobile.matches) return;
    const r = how.getBoundingClientRect(),
      zoom = +getComputedStyle(how).getPropertyValue("--zoom") || 1,
      // Browsers differ on whether a rectangle includes the page's own scale.
      view = (innerHeight * (r.height / how.offsetHeight || 1)) / zoom;
    if (r.bottom < 0 || r.top > view) return;
    const i = Math.max(
      0,
      Math.min(
        3,
        Math.floor(
          ((view * 0.24 - r.top) / Math.max(1, r.height - view)) *
            4,
        ),
      ),
    );
    if (scrollStep !== i) {
      scrollStep = i;
      step(i);
    }
  }
  addEventListener("scroll", track, { passive: true });
  track();
  const states = $("states");
  const pose = choose(
    ".modes",
    (i, b, manual) => {
      const [turn, yaw, size] = [
        [-8, 0, 0.9],
        [8, -18, 1],
        [26, 25, 0.87],
        [-16, 34, 1],
        [0, -42, 0.78],
        [-4, 5, 1.09],
      ][i];
      for (const [k, v] of Object.entries({
        turn: turn + "deg",
        yaw: yaw + "deg",
        size,
      }))
        states.style.setProperty("--" + k, v);
      speak(
        states,
        [
          "Ask Flick",
          "Listening",
          "Working · Write a note",
          "Waiting for you",
          "Paused · Say “go on”",
          "Done · Note written",
        ][i],
      );
      timers.delete(states);
      if (!manual) later(states, 2850, () => pose((i + 1) % 6));
    },
    -1,
  );
  pose(reduced.matches ? 5 : 0);
  const interrupt = $("interrupt"),
    envelope = one(".envelope"),
    job = one(".job");
  choose(
    ".speech",
    (i, b) => {
      speak(
        interrupt,
        b.textContent,
        ["20 guests", "Title added", "Mail", "Stopped", "Working"][i],
      );
      timers.delete(interrupt);
      interrupt.classList.toggle("held", i === 3);
      envelope.hidden = true;
      if (i === 0) {
        one(".guests strong").textContent = "20";
        guests(20);
      }
      if (i === 1) $("occasion").textContent = "Friday dinner";
      job.textContent = [
        "Guest count updated",
        "Title added",
        "Next · Open Mail",
        "Stopped",
        "Filling in the guest list…",
      ][i];
      if (i === 2) {
        const open = () => {
          envelope.hidden = false;
          job.textContent = "Mail opened";
        };
        if (reduced.matches) open();
        else later(interrupt, 1200, open);
      }
      const cursor = one(".pointer", interrupt);
      cursor.style.left = ["79%", "28%", "92%", "51%", "72%"][i];
      cursor.style.top = i === 3 ? "8%" : "69%";
      replay(cursor);
    },
    -1,
  );
  // Only offer voices the browser reports as installed on this device.
  const speech = window.speechSynthesis,
    hear = one(".spoken button");
  let voice, utterance;
  function findVoice() {
    voice = speech
      ?.getVoices()
      .find((v) => v.localService && v.lang.startsWith("en"));
    hear.hidden = !voice;
  }
  function quiet() {
    if (utterance) {
      speech.cancel();
      utterance = null;
    }
  }
  findVoice();
  speech?.addEventListener("voiceschanged", findVoice);
  hear.onclick = () => {
    if (!voice) return;
    quiet();
    utterance = new SpeechSynthesisUtterance(one(".spoken span").textContent);
    utterance.voice = voice;
    utterance.onend = () => (utterance = null);
    speech.speak(utterance);
  };
  choose(".requests", (i, b) => {
    quiet();
    all(".sample").forEach((sample, j) => (sample.hidden = j !== i));
    speak(
      $("askmore"),
      b.textContent,
      [
        "Done · Black and white",
        "Done · Fold a paper boat",
        "Done · 330",
        "Playing",
        "Done · Receipts",
        "Dinner with Sam at seven.",
      ][i],
    );
    replay(one(".preview"));
  });
  // Keep every example in reading order on small screens and without scripts.
  const situations = one(".situations");
  const examples = all(".voice-case", situations);
  const audience = all("h3", situations);
  const wide = matchMedia("(min-width: 761px)");
  let picked = 0;
  function selectExample(index) {
    picked = index;
    examples.forEach((example, i) => {
      example.hidden = wide.matches && i !== picked;
      one("button", audience[i])?.setAttribute("aria-pressed", i === picked);
    });
  }
  function arrangeExamples() {
    situations.classList.toggle("picker", wide.matches);
    audience.forEach((heading, i) => {
      const button = one("button", heading);
      if (wide.matches && !button) {
        const trigger = document.createElement("button");
        trigger.append(...heading.childNodes);
        trigger.setAttribute("aria-controls", examples[i].id);
        const words = one(".heard", examples[i]);
        const outcome = one("figcaption", examples[i]);
        words.id = examples[i].id + "-words";
        outcome.id = examples[i].id + "-outcome";
        trigger.setAttribute("aria-describedby", words.id + " " + outcome.id);
        trigger.onclick = () => selectExample(i);
        heading.append(trigger);
      } else if (!wide.matches && button) {
        heading.replaceChildren(...button.childNodes);
      }
    });
    selectExample(picked);
  }
  wide.addEventListener("change", arrangeExamples);
  arrangeExamples();
  const safety = $("safety"),
    gate = one(".gate"),
    send = one(".letter .action");
  function resolve(result) {
    gate.hidden = true;
    send.textContent = result;
  }
  choose("#safety .seg", (i) => {
    timers.delete(safety);
    gate.hidden = !!i;
    send.textContent = "Send";
    replay(one(".outbox"));
    if (i) {
      if (reduced.matches) resolve("Sent");
      else later(safety, 800, () => resolve("Sent"));
    }
  });
  all("button", gate).forEach(
    (b, i) => (b.onclick = () => resolve(i ? "Sent" : "Draft")),
  );
  // Esc stops both the CSS timelines and the shared clocks, without losing the active request.
  const blocked = [];
  const sceneControls = all(
    ".scene button:not(.build button),.scene input,.scene video",
  );
  let first = false,
    escTimer,
    priorFocus;
  function escape() {
    if (frozen) return;
    if (!first) {
      first = true;
      one(".brake button").classList.add("down");
      escTimer = setTimeout(() => {
        first = false;
        one(".brake button").classList.remove("down");
      }, 1600);
      return;
    }
    clearTimeout(escTimer);
    first = false;
    frozen = true;
    if (onScreen) rolling = !movie.paused;
    movie.pause();
    quiet();
    priorFocus = document.activeElement;
    document.body.classList.add("stopped");
    for (const a of document.getAnimations())
      if (a.playState === "running") {
        a.pause();
        blocked.push(a);
      }
    for (const control of sceneControls) control.inert = true;
    $("demo").inert = true;
    $("restart").hidden = false;
    one("#restart button").focus({ preventScroll: true });
  }
  all(".brake button").forEach((b) => (b.onclick = escape));
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.repeat) escape();
  });
  one("#restart button").onclick = () => {
    frozen = false;
    document.body.classList.remove("stopped");
    roll();
    for (const a of blocked.splice(0)) a.play();
    for (const control of sceneControls) control.inert = false;
    $("demo").inert = false;
    priorFocus?.focus({ preventScroll: true });
    $("restart").hidden = true;
    one(".brake button").classList.remove("down");
  };
  const pair = one(".pair");

  all(".switches input").forEach(
    (input, i) =>
      (input.onchange = () => {
        flick($("privacy"), [0.26, 0.51], [0.77, 0.51]);
        pair.classList.toggle(i ? "reveal" : "private", input.checked);
        if (i)
          all(".secret").forEach((el) => {
            el.textContent = input.checked ? "example" : "••••••••";
            el.setAttribute(
              "aria-label",
              input.checked
                ? "Visible example password"
                : el.closest(".received")
                  ? "Password blacked out"
                  : "Masked password",
            );
          });
      }),
  );
  one(".phone").onclick = () => {
    flick(one(".devices2"), [0.12, 0.5], [0.76, 0.47]);
    replay($("link"));
    speak($("link"), "Add 47 and 38", "Done · 85");
  };
  choose(
    "#install .seg",
    (i) => all("#install article").forEach((a, j) => (a.hidden = i !== j)),
    Math.max(0, os - 1),
  );
  reduced.addEventListener("change", () => {
    if (reduced.matches) {
      step(3, true);
      pose(5, true);
      for (const job of [...timers.values()]) job.fn();
      timers.clear();
    } else {
      pose(0);
      track();
    }
  });
  one("#home a").href = links[0].href;
  one("#home a").textContent = links[0].textContent;
  one(".build button").onclick = async (e) => {
    const b = e.currentTarget,
      pre = one(".build pre");
    try {
      await navigator.clipboard.writeText(pre.textContent);
      b.textContent = "Copied";
    } catch {
      const range = document.createRange();
      range.selectNodeContents(pre);
      getSelection().removeAllRanges();
      getSelection().addRange(range);
      b.textContent = "Text selected";
    }
  };
  for (const el of all(".job,.letter .action,#how h2,#askmore .island span"))
    el.setAttribute("aria-live", "polite");
})();

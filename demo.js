const $ = (id) => document.getElementById(id);
const links = [...$("downloads").children],
  ua = navigator.userAgent;
const os =
  /iPhone|iPad|iPod/.test(ua) ||
  (/Mac/.test(ua) && navigator.maxTouchPoints > 1)
    ? 5
    : /Android/.test(ua)
      ? 3
      : /Windows/.test(ua)
        ? 2
        : /Mac/.test(ua)
          ? 1
          : /Linux.*x86_64/i.test(ua)
            ? 4
            : 0;
if (os) {
  links[0].textContent =
    (os === 5 ? "" : "Download for ") + links[os].textContent.trim();
  links[0].href = links[os].href;
  links[os].hidden = true;
}
$("keys").innerHTML = "C ± % ÷ 7 8 9 × 4 5 6 − 1 2 3 + 0 . ← ="
  .split(" ")
  .map((k) => "<span>" + k + "</span>")
  .join("");
const choices = [...$("choices").children],
  control = $("control"),
  ask = $("ask"),
  cursor = $("cursor"),
  desk = $("desk");
const requests = [
  "Write a shopping list with milk, eggs and bread",
  "Set the guest count to twelve",
  "Email Sam Lee that dinner is at seven",
];
const statusLine = document.querySelector("[role=status]");
let scene = 0,
  visible = false,
  sequence,
  phase,
  elapsed,
  previous,
  position,
  waiting = false,
  finished = false,
  manual = false;
function point(el, f = 0.5) {
  const r = el.getBoundingClientRect(),
    bounds = desk.getBoundingClientRect(),
    size = bounds.width / desk.offsetWidth || 1; // The page may be scaled by the style sheet.
  return [
    (r.left - bounds.left + r.width * f) / size,
    (r.top - bounds.top + r.height / 2) / size,
  ];
}
function place(x, y, scale = 1) {
  position = [x, y];
  cursor.style.transform =
    "translate(" + x + "px," + y + "px) scale(" + scale + ")";
}
function* fly(target) {
  const [x, y] = position,
    dx = target[0] - x,
    dy = target[1] - y,
    d = Math.hypot(dx, dy);
  const bend = Math.min(0.14, 70 / (d || 1)) * (dx >= 0 ? 1 : -1);
  yield {
    ms: Math.min(1100, Math.max(450, d / 0.9)),
    paint(t) {
      const u = t < 0.5 ? 5 * t ** 3 : 1 - 4 * (1 - t) ** 3,
        b = 2 * u * (1 - u) * bend;
      place(
        x + dx * u + dy * b,
        y + dy * u - dx * b,
        1 + 0.1 * Math.sin(Math.PI * u),
      );
    },
  };
}
function* hear(sentence) {
  $("state").textContent = "Listening";
  const words = sentence.split(" ");
  yield {
    ms: words.length * 340,
    paint(t) {
      $("words").textContent = words
        .slice(0, 1 + Math.floor(t * words.length))
        .join(" ");
      $("bars").innerHTML = Array.from(
        { length: 14 },
        (_, i) =>
          '<i style="height:' +
          (3 + 15 * Math.sin(i * 4 + t * 24) ** 2) +
          'px"></i>',
      ).join("");
    },
  };
  $("bars").replaceChildren();
  $("state").textContent = "Working";
}
function* type(el, text) {
  const [x, y] = point(el, 0.54);
  yield* fly([x, y]);
  const ring = $("ring");
  const paint = (t) => {
    const u = 1 - (1 - t) ** 2;
    ring.style.cssText =
      "left:" +
      x +
      "px;top:" +
      y +
      "px;opacity:" +
      0.9 * (1 - u) +
      ";border-width:" +
      (2 - 1.2 * u) +
      "px;transform:scale(" +
      (0.35 + 0.9 * u) +
      ")";
  };
  yield { ms: 450, paint: (t) => paint(0.75 * t) };
  yield {
    ms: 150,
    paint: (t) => {
      paint(0.75 + 0.25 * t);
      place(x + 16 * t, y + 18 * t);
    },
  };
  yield {
    ms: Math.max(600, text.length * 105),
    paint: (t) => (el.textContent = text.slice(0, Math.ceil(t * text.length))),
  };
}
function* finish(label) {
  $("state").textContent = label;
  statusLine.textContent =
    label +
    " — " +
    [
      $("list").textContent,
      "Guests: " + $("count").textContent,
      $("send").textContent,
    ][scene];
  yield { ms: 800 };
  const home = fly(point($("mark")));
  const trip = home.next().value;
  yield trip;
  cursor.toggleAttribute("hidden", true);
  $("mark").style.opacity = 1;
  yield { ms: 1700 - trip.ms };
  $("state").textContent = "Ask Flick";
}
function* run() {
  yield* hear(requests[scene]);
  cursor.toggleAttribute("hidden", false);
  place(...point($("mark")));
  $("mark").style.opacity = 0.28;
  if (scene === 0) yield* type($("list"), "Milk\nEggs\nBread");
  if (scene === 1) {
    yield* type($("count"), "12");
    yield* hear("No, make it twenty");
    yield* type($("count"), "20");
  }
  if (scene === 2) {
    yield* type($("body"), "Dinner is at seven.");
    yield* fly(point($("send")));
    waiting = true;
    ask.hidden = false;
    const [x, y] = position;
    ask.style.left =
      Math.max(
        6,
        Math.min(
          desk.clientWidth - ask.offsetWidth - 6,
          x - ask.offsetWidth - 48,
        ),
      ) + "px";
    ask.style.top = (x - ask.offsetWidth < 56 ? y + 25 : y - 20) + "px";
    $("state").textContent = "Waiting for you";
    statusLine.textContent = "Send to Sam Lee? Cancel or Do it.";
    if (reduced.matches)
      ask.querySelector("button").focus({ preventScroll: true });
    yield {
      ms: 15000,
      paint: (t) =>
        ($("clock").textContent = reduced.matches
          ? "–"
          : Math.ceil(15 * (1 - t))),
    };
    return;
  }
  $("state").textContent = "Checking";
  yield { ms: 750 };
  yield* finish("Done");
}
function update() {
  control.textContent = finished
    ? "Replay"
    : reduced.matches
      ? waiting
        ? "Choose below"
        : "Next step"
      : paused
        ? "Resume"
        : "Pause";
  control.hidden = waiting && reduced.matches;
}
function advance() {
  phase = sequence.next().value;
  elapsed = 0;
  finished = !phase;
  phase?.paint?.(0);
  update();
}
function decide(yes) {
  if (!waiting) return;
  paused = false;
  const focused = ask.contains(document.activeElement);
  waiting = false;
  ask.hidden = true;
  $("send").textContent = yes ? "Sent" : "Draft";
  sequence = finish(yes ? "Done" : "Cancelled");
  advance();
  if (focused) control.focus();
}
function start(i, clicked = false) {
  scene = i;
  manual = clicked;
  finished = paused = waiting = false;
  choices.forEach((b, j) => {
    b.setAttribute("aria-pressed", i === j);
    $(["note", "form", "mail"][j]).hidden = i !== j;
  });
  $("title").textContent = ["Notes", "Reservation", "New message"][i];
  for (const id of ["list", "count", "body", "bars"]) $(id).replaceChildren();
  $("send").textContent = "Send";
  $("mark").style.opacity = 1;
  $("ring").style.opacity = 0;
  cursor.toggleAttribute("hidden", true);
  ask.hidden = true;
  sequence = run();
  advance();
  if (reduced.matches) phase.paint(1);
}
function frame(now) {
  const delta = Math.min(80, now - previous || 0);
  previous = now;
  if (!document.body.classList.contains("stopped") && visible && !paused && !reduced.matches && !document.hidden) {
    if (finished) {
      if (!manual && scene === 0) start(0);
    } else if (!(
      waiting &&
      (ask.matches(":hover") || ask.contains(document.activeElement))
    )) {
      elapsed += delta;
      phase.paint?.(Math.min(1, elapsed / phase.ms));
      if (elapsed >= phase.ms) {
        if (waiting) decide(false);
        else advance();
      }
    }
  }
  requestAnimationFrame(frame);
}
control.onclick = () => {
  if (finished) start(scene, true);
  else if (reduced.matches) {
    phase.paint?.(1);
    advance();
    while (phase && !waiting && phase.ms <= 450) {
      phase.paint?.(1);
      advance();
    }
    phase?.paint?.(1);
  } else {
    paused = !paused;
    update();
  }
};
choices.forEach((b, i) => (b.onclick = () => start(i, true)));
ask
  .querySelectorAll("button")
  .forEach((b, i) => (b.onclick = () => decide(i === 1)));
$("choices").hidden = false;
new IntersectionObserver(([entry]) => (visible = entry.isIntersecting)).observe(
  desk,
);
reduced.addEventListener("change", () => start(scene, true));
let width = desk.clientWidth;
new ResizeObserver(() => {
  if (width !== desk.clientWidth) {
    width = desk.clientWidth;
    start(scene, manual);
  }
}).observe(desk);
start(0);
requestAnimationFrame(frame);

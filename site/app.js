/*
 * RBS Product Site — Interactive Controls, Native EN/TR Switch, & GPU Parallax
 */

(function () {
  "use strict";

  const prefersReducedMotion =
    window.matchMedia &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  // Snapshot initial English DOM strings so English requires zero duplication
  const enSnapshot = {
    text: {},
    html: {},
    title: document.title,
    description:
      (document.querySelector('meta[name="description"]') || {}).content || "",
  };

  const enCaptions = {
    "tab.caption.0":
      "<strong>Stream 16:9 and 9:16 at once:</strong> Frame horizontal and vertical layouts from the exact same camera and screen capture without capturing twice.",
    "tab.caption.1":
      "<strong>Preview before going live:</strong> Stage lower thirds and layout tweaks on the left canvas in Studio Mode, then cut cleanly to Program.",
    "tab.caption.2":
      "<strong>Every action on ⌘K:</strong> Start recording, drop timeline markers (M), switch scenes, or jump straight to any setting without digging through menus.",
    "tab.caption.3":
      "<strong>Broadcast loudness built in:</strong> Hit -14 LUFS consistently with real-time EBU R128 Short-term, Integrated, and True Peak metering inside the mixer.",
    "tab.caption.4":
      "<strong>AI assistance that respects live air:</strong> Connect Claude or Cursor via local MCP to build scenes while automatically blocking risky on-air cuts.",
  };

  let currentLang = "en";
  let currentShot = 0;
  let currentScene = "talk";

  document.querySelectorAll("[data-i18n]").forEach((el) => {
    enSnapshot.text[el.getAttribute("data-i18n")] = el.textContent;
  });
  document.querySelectorAll("[data-i18n-html]").forEach((el) => {
    enSnapshot.html[el.getAttribute("data-i18n-html")] = el.innerHTML;
  });

  function t(key) {
    if (currentLang === "tr" && window.RBS_I18N && window.RBS_I18N.tr[key]) {
      return window.RBS_I18N.tr[key];
    }
    if (enCaptions[key]) return enCaptions[key];
    if (enSnapshot.html[key] !== undefined) return enSnapshot.html[key];
    return enSnapshot.text[key] || key;
  }

  // --- Studio Showcase Tabs, Arrows, Dots & Keyboard ---
  const viewTabs = Array.from(document.querySelectorAll(".view-tab"));
  const slides = Array.from(document.querySelectorAll(".showcase-slide"));
  const dots = Array.from(document.querySelectorAll(".showcase-dot"));
  const captionEl = document.getElementById("showcase-caption");
  const prevBtn = document.getElementById("stage-prev");
  const nextBtn = document.getElementById("stage-next");

  function updateCaption() {
    if (captionEl) {
      captionEl.innerHTML = t("tab.caption." + currentShot);
    }
  }

  function selectShot(index) {
    const count = viewTabs.length;
    if (!count) return;
    currentShot = ((index % count) + count) % count;

    viewTabs.forEach((tab, i) => {
      tab.setAttribute("aria-selected", i === currentShot ? "true" : "false");
    });
    slides.forEach((slide, i) => {
      if (i === currentShot) {
        slide.removeAttribute("hidden");
      } else {
        slide.setAttribute("hidden", "");
      }
    });
    dots.forEach((dot, i) => {
      dot.setAttribute("aria-current", i === currentShot ? "true" : "false");
    });
    updateCaption();
  }

  viewTabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      selectShot(Number(tab.getAttribute("data-shot") || "0"));
    });
  });

  dots.forEach((dot) => {
    dot.addEventListener("click", () => {
      selectShot(Number(dot.getAttribute("data-dot") || "0"));
    });
  });

  if (prevBtn) {
    prevBtn.addEventListener("click", () => selectShot(currentShot - 1));
  }
  if (nextBtn) {
    nextBtn.addEventListener("click", () => selectShot(currentShot + 1));
  }

  document.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const tag = (e.target && e.target.tagName) || "";
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    if (e.key >= "1" && e.key <= "5") {
      selectShot(Number(e.key) - 1);
    }
  });

  // --- Unsigned Build Helper Drawer ---
  const unsignedBtn = document.getElementById("unsigned-toggle");
  const unsignedDrawer = document.getElementById("unsigned-drawer");
  if (unsignedBtn && unsignedDrawer) {
    unsignedBtn.addEventListener("click", () => {
      const hidden = unsignedDrawer.hasAttribute("hidden");
      if (hidden) {
        unsignedDrawer.removeAttribute("hidden");
        unsignedBtn.setAttribute("aria-expanded", "true");
      } else {
        unsignedDrawer.setAttribute("hidden", "");
        unsignedBtn.setAttribute("aria-expanded", "false");
      }
    });
  }

  // --- Interactive Sleeping-Sources Demo ---
  const sceneTabs = Array.from(document.querySelectorAll(".scene-tab"));
  const sourceItems = Array.from(document.querySelectorAll("#sim-nodes .source-item"));
  const rbsBar = document.getElementById("sim-rbs-bar");
  const rbsRatio = document.getElementById("sim-rbs-ratio");

  function updateSleepDemo(sceneId) {
    currentScene = sceneId;
    sceneTabs.forEach((tab) => {
      const selected = tab.getAttribute("data-scene") === sceneId;
      tab.setAttribute("aria-selected", selected ? "true" : "false");
    });

    let activeCount = 0;
    sourceItems.forEach((item) => {
      const scenes = (item.getAttribute("data-scenes") || "").split(",");
      const active = scenes.includes(sceneId);
      if (active) activeCount += 1;

      item.classList.toggle("is-active", active);
      item.classList.toggle("is-sleeping", !active);

      const statusEl = item.querySelector(".source-status-text");
      if (statusEl) {
        const attr =
          currentLang === "tr"
            ? active
              ? "data-active-tr"
              : "data-sleep-tr"
            : active
              ? "data-active-en"
              : "data-sleep-en";
        statusEl.textContent = statusEl.getAttribute(attr) || "";
      }
    });

    if (rbsBar && sourceItems.length > 0) {
      rbsBar.style.width =
        Math.round((activeCount / sourceItems.length) * 100) + "%";
    }
    if (rbsRatio) {
      rbsRatio.textContent = activeCount + " / " + sourceItems.length;
    }
  }

  sceneTabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      updateSleepDemo(tab.getAttribute("data-scene") || "talk");
    });
  });

  // --- Interactive Stream Deck + Hardware Unit (RBS integrations/stream-deck SVG design) ---
  const SD_MARK =
    "M33.30 5.75 Q33.30 4.25 34.60 5.00 L54.08 16.25 Q55.38 17.00 54.08 17.75 L41.96 24.75 Q40.66 25.50 39.36 24.75 L34.60 22.00 Q33.30 21.25 33.30 19.75 Z M55.38 20.00 Q56.68 19.25 56.68 20.75 L56.68 43.25 Q56.68 44.75 55.38 44.00 L43.26 37.00 Q41.96 36.25 41.96 34.75 L41.96 29.25 Q41.96 27.75 43.26 27.00 Z M54.08 46.25 Q55.38 47.00 54.08 47.75 L34.60 59.00 Q33.30 59.75 33.30 58.25 L33.30 44.25 Q33.30 42.75 34.60 42.00 L39.36 39.25 Q40.66 38.50 41.96 39.25 Z M30.70 58.25 Q30.70 59.75 29.40 59.00 L9.92 47.75 Q8.62 47.00 9.92 46.25 L22.04 39.25 Q23.34 38.50 24.64 39.25 L29.40 42.00 Q30.70 42.75 30.70 44.25 Z M8.62 44.00 Q7.32 44.75 7.32 43.25 L7.32 20.75 Q7.32 19.25 8.62 20.00 L20.74 27.00 Q22.04 27.75 22.04 29.25 L22.04 34.75 Q22.04 36.25 20.74 37.00 Z M9.92 17.75 Q8.62 17.00 9.92 16.25 L29.40 5.00 Q30.70 4.25 30.70 5.75 L30.70 19.75 Q30.70 21.25 29.40 22.00 L24.64 24.75 Q23.34 25.50 22.04 24.75 Z";

  const SD_GLYPHS = {
    scene:
      '<path d="M208,36H48A28,28,0,0,0,20,64V176a28,28,0,0,0,28,28H208a28,28,0,0,0,28-28V64A28,28,0,0,0,208,36Zm4,140a4,4,0,0,1-4,4H48a4,4,0,0,1-4-4V64a4,4,0,0,1,4-4H208a4,4,0,0,1,4,4Zm-40,52a12,12,0,0,1-12,12H96a12,12,0,0,1,0-24h64A12,12,0,0,1,172,228Z"/>',
    stream:
      '<path d="M128,84a44,44,0,1,0,44,44A44.05,44.05,0,0,0,128,84Zm0,64a20,20,0,1,1,20-20A20,20,0,0,1,128,148Zm77.39,12.7A83.94,83.94,0,0,1,190.61,184a12,12,0,0,1-17.89-16,59.92,59.92,0,0,0,0-80,12,12,0,0,1,17.89-16,84.07,84.07,0,0,1,14.78,88.7ZM83.28,168a12,12,0,0,1-17.89,16,83.94,83.94,0,0,1,0-112A12,12,0,0,1,83.28,88a59.92,59.92,0,0,0,0,80ZM252,128a123.63,123.63,0,0,1-35.43,86.78A12,12,0,1,1,199.43,198a99.88,99.88,0,0,0,0-140,12,12,0,0,1,17.14-16.8A123.63,123.63,0,0,1,252,128ZM56.57,198a12,12,0,0,1-17.14,16.8,123.89,123.89,0,0,1,0-173.56A12,12,0,0,1,56.57,58a99.88,99.88,0,0,0,0,140Z"/>',
    stop: '<path d="M216,56V200a16,16,0,0,1-16,16H56a16,16,0,0,1-16-16V56A16,16,0,0,1,56,40H200A16,16,0,0,1,216,56Z"/>',
    recordIdle:
      '<path d="M128,20A108,108,0,1,0,236,128,108.12,108.12,0,0,0,128,20Zm0,192a84,84,0,1,1,84-84A84.09,84.09,0,0,1,128,212Zm0-148a64,64,0,1,0,64,64A64.07,64.07,0,0,0,128,64Zm0,104a40,40,0,1,1,40-40A40,40,0,0,1,128,168Z"/>',
    speakerOn:
      '<path d="M157.27,21.22a12,12,0,0,0-12.64,1.31L75.88,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V32A12,12,0,0,0,157.27,21.22ZM36,100H68v56H36Zm104,99.46L92,162.13V93.87l48-37.33ZM212,128a44,44,0,0,1-11,29.11,12,12,0,1,1-18-15.88,20,20,0,0,0,0-26.43,12,12,0,0,1,18-15.86A43.94,43.94,0,0,1,212,128Zm40,0a83.87,83.87,0,0,1-21.39,56,12,12,0,0,1-17.89-16,60,60,0,0,0,0-80,12,12,0,1,1,17.88-16A83.87,83.87,0,0,1,252,128Z"/>',
    speakerOff:
      '<path d="M157.27,21.22a12,12,0,0,0-12.64,1.31L75.88,76H32A20,20,0,0,0,12,96v64a20,20,0,0,0,20,20H75.88l68.75,53.47A12,12,0,0,0,164,224V32A12,12,0,0,0,157.27,21.22ZM36,100H68v56H36Zm104,99.47L92,162.12V93.88l48-37.34Zm108.49-55.95a12,12,0,0,1-17,17L216,145l-15.51,15.52a12,12,0,0,1-17-17L199,128l-15.52-15.51a12,12,0,0,1,17-17L216,111l15.51-15.51a12,12,0,0,1,17,17L233,128Z"/>',
    filter:
      '<path d="M252,152a12,12,0,0,1-12,12H228v12a12,12,0,0,1-24,0V164H192a12,12,0,0,1,0-24h12V128a12,12,0,0,1,24,0v12h12A12,12,0,0,1,252,152ZM56,76H68V88a12,12,0,0,0,24,0V76h12a12,12,0,1,0,0-24H92V40a12,12,0,0,0-24,0V52H56a12,12,0,0,0,0,24ZM184,188h-4v-4a12,12,0,0,0-24,0v4h-4a12,12,0,0,0,0,24h4v4a12,12,0,0,0,24,0v-4h4a12,12,0,0,0,0-24ZM222.14,82.83,82.82,222.14a20,20,0,0,1-28.28,0L33.85,201.46a20,20,0,0,1,0-28.29L173.17,33.86a20,20,0,0,1,28.28,0l20.69,20.68A20,20,0,0,1,222.14,82.83ZM159,112,144,97,53.65,187.31l15,15Zm43.31-43.31-15-15L161,80l15,15Z"/>',
    marker:
      '<path d="M40.14,46.88A12,12,0,0,0,36,56V224a12,12,0,0,0,24,0V181.72c22.84-17.12,42.1-9.12,70.68,5,16.23,8,34.74,17.2,54.8,17.2,14.72,0,30.28-4.94,46.38-18.88A12,12,0,0,0,236,176V56a12,12,0,0,0-19.86-9.07c-24.71,21.41-44.53,13.31-74.82-1.68C113.19,31.27,78.17,13.94,40.14,46.88ZM212,170.26c-22.84,17.13-42.1,9.11-70.68-5C118.16,153.76,90.33,140,60,153.87V61.69c22.84-17.12,42.1-9.12,70.68,5,16.23,8,34.74,17.2,54.8,17.2A63,63,0,0,0,212,78.08Z"/>',
    replay:
      '<path d="M140,80v41.21l34.17,20.5a12,12,0,1,1-12.34,20.58l-40-24A12,12,0,0,1,116,128V80a12,12,0,0,1,24,0ZM128,28A99.38,99.38,0,0,0,57.24,57.34c-4.69,4.74-9,9.37-13.24,14V64a12,12,0,0,0-24,0v40a12,12,0,0,0,12,12H72a12,12,0,0,0,0-24H57.77C63,86,68.37,80.22,74.26,74.26a76,76,0,1,1,1.58,109,12,12,0,0,0-16.48,17.46A100,100,0,1,0,128,28Z"/>',
  };

  function escSvg(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
  }

  // Exact RBS Stream Deck key layout & colour tokens from integrations/stream-deck/src/pictures/
  function drawRbsKeySvg(opts) {
    const tone = opts.tone || "neutral";
    const palettes = {
      neutral: { main: "#f4f5f7", top: "#2d3038", bot: "#1a1c21", text: "#f4f5f7" },
      dim: { main: "#7b808b", top: "#22242a", bot: "#16171b", text: "#7b808b" },
      accent: { main: "#4c9aff", top: "#35619d", bot: "#1b293f", text: "#f4f5f7" },
      live: { main: "#ff4d57", top: "#6b1d25", bot: "#320f14", text: "#f4f5f7" },
      warn: { main: "#f5b942", top: "#2d2a22", bot: "#1a1914", text: "#f5b942" },
      go: { main: "#34c77b", top: "#1f4d36", bot: "#0e2519", text: "#f4f5f7" },
    };
    const pal = palettes[tone] || palettes.neutral;
    const gid = "sdg_" + tone;
    const cy = 50;
    const rad = 31;
    const scale = 0.62;
    const ring = opts.ring
      ? '<circle cx="72" cy="' + cy + '" r="' + (rad + 5) + '" fill="none" stroke="' + pal.main + '" stroke-width="3" stroke-opacity="0.72"/>'
      : "";
    const dot = opts.dot
      ? '<circle cx="95" cy="' + (cy - 23) + '" r="6" fill="' + pal.main + '" stroke="' + pal.top + '" stroke-width="2.5"/>'
      : "";
    const body = opts.sub
      ? '<text x="72" y="108" text-anchor="middle" font-family="Inter, Segoe UI, sans-serif" font-size="17.5" font-weight="650" fill="' + pal.text + '">' + escSvg(opts.label) + "</text>" +
        '<text x="72" y="129" text-anchor="middle" font-family="JetBrains Mono, monospace" font-size="15.5" font-weight="500" fill="' + pal.text + '" fill-opacity="0.82">' + escSvg(opts.sub) + "</text>"
      : '<text x="72" y="119" text-anchor="middle" font-family="Inter, Segoe UI, sans-serif" font-size="18" font-weight="650" fill="' + pal.text + '">' + escSvg(opts.label) + "</text>";

    return (
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 144">' +
      '<defs><linearGradient id="' + gid + '" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="' + pal.top + '"/><stop offset="1" stop-color="' + pal.bot + '"/></linearGradient></defs>' +
      '<rect width="144" height="144" rx="24" fill="url(#' + gid + ')"/>' +
      '<rect x="2" y="2" width="140" height="140" rx="22" fill="none" stroke="#8a63ff" stroke-opacity="0.65" stroke-width="3.5"/>' +
      ring +
      '<circle cx="72" cy="' + cy + '" r="' + rad + '" fill="' + pal.main + '" fill-opacity="' + (tone === "neutral" ? "0.1" : "0.18") + '"/>' +
      '<g transform="translate(' + (72 - 32 * scale) + " " + (cy - 32 * scale) + ") scale(" + scale + ')" fill="' + pal.main + '">' +
      '<g transform="scale(0.25)">' + opts.glyph + "</g></g>" +
      dot +
      '<g transform="translate(11 11) scale(0.34375)"><path d="' + SD_MARK + '" fill="#8a63ff"/></g>' +
      body +
      "</svg>"
    );
  }

  const sdState = {
    scene: 1,
    live: true,
    recording: true,
    micMuted: false,
    bgFilter: true,
    markers: 3,
    markerFlash: false,
    replayFlash: false,
    dialsMuted: [false, false, false, false],
    dialDb: ["-3.2 dB", "-12.0 dB", "-18.0 dB", "-1.5 dB"],
  };

  const sdGrid = document.getElementById("sd-lcd-grid");

  function renderStreamDeck() {
    if (!sdGrid) return;
    const isTr = currentLang === "tr";
    const keys = [
      {
        id: "scene1",
        glyph: SD_GLYPHS.scene,
        label: isTr ? "Ana Sahne" : "Main Desk",
        sub: sdState.scene === 1 ? (isTr ? "Yayında" : "On air") : (isTr ? "Sahne 1" : "Scene 1"),
        tone: sdState.scene === 1 ? "accent" : "neutral",
        dot: sdState.scene === 1,
      },
      {
        id: "scene2",
        glyph: SD_GLYPHS.scene,
        label: isTr ? "Kodlama" : "Coding",
        sub: sdState.scene === 2 ? (isTr ? "Yayında" : "On air") : (isTr ? "Sahne 2" : "Scene 2"),
        tone: sdState.scene === 2 ? "accent" : "neutral",
        dot: sdState.scene === 2,
      },
      {
        id: "live",
        glyph: SD_GLYPHS.stream,
        label: sdState.live ? (isTr ? "Yayında" : "Live") : (isTr ? "Yayın Aç" : "Go Live"),
        sub: sdState.live ? "01:42:18" : (isTr ? "Hazır" : "Idle"),
        tone: sdState.live ? "live" : "neutral",
        ring: sdState.live,
      },
      {
        id: "rec",
        glyph: sdState.recording ? SD_GLYPHS.stop : SD_GLYPHS.recordIdle,
        label: sdState.recording ? (isTr ? "Kayıtta" : "Record") : (isTr ? "Kaydet" : "Record"),
        sub: sdState.recording ? "42:18" : (isTr ? "Durdu" : "Stopped"),
        tone: sdState.recording ? "live" : "neutral",
        ring: sdState.recording,
      },
      {
        id: "mic",
        glyph: sdState.micMuted ? SD_GLYPHS.speakerOff : SD_GLYPHS.speakerOn,
        label: isTr ? "SM7B Mik" : "SM7B Mic",
        sub: sdState.micMuted ? (isTr ? "Sessiz" : "Muted") : "-3.2 dB",
        tone: sdState.micMuted ? "warn" : "neutral",
      },
      {
        id: "bg",
        glyph: SD_GLYPHS.filter,
        label: isTr ? "Arka Plan" : "BG Cutout",
        sub: sdState.bgFilter ? (isTr ? "Açık" : "Active") : (isTr ? "Kapalı" : "Off"),
        tone: sdState.bgFilter ? "accent" : "dim",
      },
      {
        id: "marker",
        glyph: SD_GLYPHS.marker,
        label: isTr ? "İşaretçi" : "Marker",
        sub: sdState.markerFlash
          ? (isTr ? "Eklendi #" + sdState.markers : "Saved #" + sdState.markers)
          : "#" + sdState.markers + " [M]",
        tone: sdState.markerFlash ? "go" : "neutral",
      },
      {
        id: "replay",
        glyph: SD_GLYPHS.replay,
        label: isTr ? "Son 60 sn" : "Replay 60s",
        sub: sdState.replayFlash ? (isTr ? "Kaydedildi" : "Saved!") : (isTr ? "Kaydet" : "Save clip"),
        tone: sdState.replayFlash ? "go" : "neutral",
      },
    ];

    if (sdGrid.children.length !== keys.length) {
      sdGrid.innerHTML = keys
        .map(
          (k) =>
            '<button type="button" class="sd-key-btn" data-sd-key="' +
            k.id +
            '" aria-label="' +
            escSvg(k.label) +
            '">' +
            drawRbsKeySvg(k) +
            "</button>"
        )
        .join("");

      sdGrid.querySelectorAll("[data-sd-key]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const id = btn.getAttribute("data-sd-key");
          if (id === "scene1") sdState.scene = 1;
          else if (id === "scene2") sdState.scene = 2;
          else if (id === "live") sdState.live = !sdState.live;
          else if (id === "rec") sdState.recording = !sdState.recording;
          else if (id === "mic") {
            sdState.micMuted = !sdState.micMuted;
            sdState.dialsMuted[0] = sdState.micMuted;
          } else if (id === "bg") sdState.bgFilter = !sdState.bgFilter;
          else if (id === "marker") {
            sdState.markers += 1;
            sdState.markerFlash = true;
            setTimeout(() => {
              sdState.markerFlash = false;
              renderStreamDeck();
            }, 900);
          } else if (id === "replay") {
            sdState.replayFlash = true;
            setTimeout(() => {
              sdState.replayFlash = false;
              renderStreamDeck();
            }, 900);
          }
          renderStreamDeck();
        });
      });
    } else {
      keys.forEach((k, idx) => {
        const btn = sdGrid.children[idx];
        if (btn) btn.innerHTML = drawRbsKeySvg(k);
      });
    }

    // Sync touch strip & rotary dials
    const stripTitles = isTr
      ? ["SM7B Mik", "Masaüstü", "Müzik Kanalı", "Ana Çıkış"]
      : ["SM7B Mic", "Desktop", "Music Bus", "Master"];

    document.querySelectorAll("[data-strip]").forEach((cell) => {
      const idx = Number(cell.getAttribute("data-strip") || "0");
      const muted = sdState.dialsMuted[idx];
      cell.classList.toggle("is-muted", muted);
      const tEl = cell.querySelector(".sd-strip-title");
      const vEl = cell.querySelector(".sd-strip-val");
      if (tEl) tEl.textContent = stripTitles[idx] || "";
      if (vEl) {
        vEl.textContent = muted
          ? isTr
            ? "Sessiz"
            : "Muted"
          : sdState.dialDb[idx];
      }
    });

    document.querySelectorAll("[data-dial]").forEach((knob) => {
      const idx = Number(knob.getAttribute("data-dial") || "0");
      knob.classList.toggle("is-muted", sdState.dialsMuted[idx]);
    });
  }

  document.querySelectorAll("[data-dial]").forEach((knob) => {
    knob.addEventListener("click", () => {
      const idx = Number(knob.getAttribute("data-dial") || "0");
      sdState.dialsMuted[idx] = !sdState.dialsMuted[idx];
      if (idx === 0) sdState.micMuted = sdState.dialsMuted[0];
      renderStreamDeck();
    });
  });

  // --- Language Switcher (EN / TR) ---
  function applyLanguage(lang) {
    currentLang = lang === "tr" ? "tr" : "en";
    document.documentElement.lang = currentLang;

    document.querySelectorAll("[data-lang-btn]").forEach((btn) => {
      const active = btn.getAttribute("data-lang-btn") === currentLang;
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });

    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      if (currentLang === "tr" && window.RBS_I18N && window.RBS_I18N.tr[key]) {
        el.textContent = window.RBS_I18N.tr[key];
      } else if (enSnapshot.text[key] !== undefined) {
        el.textContent = enSnapshot.text[key];
      }
    });

    document.querySelectorAll("[data-i18n-html]").forEach((el) => {
      const key = el.getAttribute("data-i18n-html");
      if (currentLang === "tr" && window.RBS_I18N && window.RBS_I18N.tr[key]) {
        el.innerHTML = window.RBS_I18N.tr[key];
      } else if (enSnapshot.html[key] !== undefined) {
        el.innerHTML = enSnapshot.html[key];
      }
    });

    const metaDesc = document.querySelector('meta[name="description"]');
    if (currentLang === "tr" && window.RBS_I18N && window.RBS_I18N.tr["meta.title"]) {
      document.title = window.RBS_I18N.tr["meta.title"];
      if (metaDesc) {
        metaDesc.setAttribute("content", window.RBS_I18N.tr["meta.description"]);
      }
    } else {
      document.title = enSnapshot.title;
      if (metaDesc) {
        metaDesc.setAttribute("content", enSnapshot.description);
      }
    }

    updateCaption();
    updateSleepDemo(currentScene);
    renderStreamDeck();

    try {
      localStorage.setItem("rbs_site_lang", currentLang);
    } catch (_) {
      // Ignore storage error
    }
  }

  document.querySelectorAll("[data-lang-btn]").forEach((btn) => {
    btn.addEventListener("click", () => {
      applyLanguage(btn.getAttribute("data-lang-btn"));
    });
  });

  // --- Scroll Reveal & GPU Parallax Depth ---
  const revealEls = Array.from(document.querySelectorAll(".reveal"));
  if ("IntersectionObserver" in window && !prefersReducedMotion) {
    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            entry.target.classList.add("is-visible");
            io.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.12, rootMargin: "0px 0px -40px 0px" }
    );
    revealEls.forEach((el) => io.observe(el));
  } else {
    revealEls.forEach((el) => el.classList.add("is-visible"));
  }

  const parallaxEls = Array.from(document.querySelectorAll("[data-parallax]"));
  const showcaseCard = document.getElementById("showcase-card");

  if (!prefersReducedMotion && (parallaxEls.length || showcaseCard)) {
    let ticking = false;
    function onScrollFrame() {
      ticking = false;
      const sy = window.scrollY || window.pageYOffset || 0;

      parallaxEls.forEach((el) => {
        const speed = parseFloat(el.getAttribute("data-parallax") || "0");
        const offset = Math.round(sy * speed * 10) / 10;
        el.style.transform = "translate3d(0, " + offset + "px, 0)";
      });

      // Subtle 3D perspective stage tilt on the hero Studio Window that flattens smoothly as you scroll into it
      if (showcaseCard && window.innerWidth > 768) {
        const progress = Math.min(1, Math.max(0, sy / 360));
        const rotX = ((1 - progress) * 4.5).toFixed(2);
        const scale = (0.985 + progress * 0.015).toFixed(4);
        showcaseCard.style.transform =
          "rotateX(" + rotX + "deg) scale(" + scale + ")";
      } else if (showcaseCard) {
        showcaseCard.style.transform = "none";
      }
    }

    window.addEventListener(
      "scroll",
      () => {
        if (!ticking) {
          ticking = true;
          window.requestAnimationFrame(onScrollFrame);
        }
      },
      { passive: true }
    );
    onScrollFrame();
  }

  // --- Initial Language Selection ---
  let initialLang = "en";
  const params = new URLSearchParams(window.location.search);
  if (params.get("lang") === "tr" || params.get("lang") === "en") {
    initialLang = params.get("lang");
  } else {
    try {
      const saved = localStorage.getItem("rbs_site_lang");
      if (saved === "tr" || saved === "en") {
        initialLang = saved;
      }
    } catch (_) {
      // Ignore storage error
    }
  }

  if (initialLang !== "en") {
    applyLanguage(initialLang);
  } else {
    updateSleepDemo(currentScene);
    renderStreamDeck();
  }
})();

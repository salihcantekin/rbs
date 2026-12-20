/*
 * RBS command reference: loads commands.json (generated from the code by
 * crates/rbs-mcp/tests/command_reference.rs) and filters it as you type.
 * Links: commands.html#record.start opens one command, commands.html?q=profile searches.
 */

(function () {
  "use strict";

  const listEl = document.getElementById("cmd-list");
  const queryEl = document.getElementById("cmd-query");
  const groupEl = document.getElementById("cmd-group");
  const countEl = document.getElementById("cmd-count");
  const errorEl = document.getElementById("cmd-error");

  let lang = "en";
  let commands = [];
  const cards = new Map();

  const en = {
    "cmd.count": "{n} of {total} commands",
    "cmd.none": "No command matches.",
    "cmd.params": "Parameters",
    "cmd.noparams": "No parameters.",
    "cmd.required": "required",
    "cmd.optional": "optional",
    "cmd.values": "Values",
    "cmd.example": "Example request",
    "cmd.copy": "Copy",
    "cmd.copied": "Copied",
    "cmd.scope": "scope",
    "cmd.effect": "effect",
    "cmd.link": "Link to this command",
  };

  function t(key) {
    const tr = window.RBS_I18N && window.RBS_I18N.tr;
    if (lang === "tr" && tr && tr[key]) return tr[key];
    return en[key] || key;
  }

  // Text with `code` spans, built without innerHTML.
  function rich(parent, text) {
    String(text || "")
      .split("`")
      .forEach((part, i) => {
        if (!part) return;
        if (i % 2 === 1) {
          const code = document.createElement("code");
          code.textContent = part;
          parent.appendChild(code);
        } else {
          parent.appendChild(document.createTextNode(part));
        }
      });
    return parent;
  }

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function badge(kind, value) {
    const b = el("span", "cmd-badge cmd-" + kind + "-" + value);
    b.appendChild(el("span", "cmd-badge-key", t("cmd." + kind)));
    b.appendChild(document.createTextNode(" " + value));
    b.title = t("cmd." + kind) + ": " + value;
    return b;
  }

  function haystack(c) {
    const parts = [c.name, c.summary, c.description, c.scope, c.effect];
    c.params.forEach((p) => {
      parts.push(p.name, p.description);
      p.values.forEach((v) => parts.push(v.value));
    });
    return parts.join(" ").toLowerCase();
  }

  function renderBody(c, body) {
    body.replaceChildren();
    body.appendChild(rich(el("p", "cmd-desc"), c.description));
    body.appendChild(el("h3", "cmd-sub", t("cmd.params")));
    if (!c.params.length) {
      body.appendChild(el("p", "cmd-muted", t("cmd.noparams")));
    } else {
      const ul = el("ul", "cmd-params");
      c.params.forEach((p) => {
        const li = el("li", "cmd-param");
        const head = el("div", "cmd-param-head");
        head.appendChild(el("code", "cmd-param-name", p.name));
        head.appendChild(el("span", "cmd-param-type", p.type));
        head.appendChild(
          el(
            "span",
            p.required ? "cmd-req" : "cmd-opt",
            p.required ? t("cmd.required") : t("cmd.optional")
          )
        );
        li.appendChild(head);
        if (p.description) li.appendChild(rich(el("p", "cmd-param-desc"), p.description));
        if (p.values.length) {
          const vl = el("ul", "cmd-values");
          vl.setAttribute("aria-label", t("cmd.values"));
          p.values.forEach((v) => {
            const vi = el("li");
            vi.appendChild(el("code", "", v.value));
            if (v.description) {
              vi.appendChild(document.createTextNode(" "));
              rich(vi, v.description);
            }
            vl.appendChild(vi);
          });
          li.appendChild(vl);
        }
        ul.appendChild(li);
      });
      body.appendChild(ul);
    }
    body.appendChild(el("h3", "cmd-sub", t("cmd.example")));
    const ex = el("div", "cmd-example");
    ex.appendChild(el("pre", "", c.example));
    const copy = el("button", "cmd-copy", t("cmd.copy"));
    copy.type = "button";
    copy.addEventListener("click", () => {
      if (!navigator.clipboard) return;
      navigator.clipboard.writeText(c.example).then(() => {
        copy.textContent = t("cmd.copied");
        setTimeout(() => (copy.textContent = t("cmd.copy")), 1500);
      });
    });
    ex.appendChild(copy);
    body.appendChild(ex);
  }

  function card(c) {
    const d = el("details", "cmd-card");
    d.id = c.name;
    const s = el("summary", "cmd-head");
    s.appendChild(el("code", "cmd-name", c.name));
    const badges = el("span", "cmd-badges");
    badges.appendChild(badge("scope", c.scope));
    badges.appendChild(badge("effect", c.effect));
    s.appendChild(badges);
    s.appendChild(rich(el("span", "cmd-summary"), c.summary));
    d.appendChild(s);
    const body = el("div", "cmd-body");
    d.appendChild(body);
    d.addEventListener("toggle", () => {
      if (d.open) {
        renderBody(c, body);
        history.replaceState(null, "", "#" + c.name);
      }
    });
    return d;
  }

  function apply() {
    const words = queryEl.value.toLowerCase().split(/\s+/).filter(Boolean);
    const group = groupEl.value;
    let shown = 0;
    // Commands whose name matches come first, then those that only mention the words.
    const named = [];
    const mentioned = [];
    commands.forEach((c) => {
      const ok =
        (!group || c.name.split(".")[0] === group) &&
        words.every((w) => c._hay.includes(w));
      cards.get(c.name).hidden = !ok;
      if (!ok) return;
      shown += 1;
      (words.some((w) => c.name.includes(w)) ? named : mentioned).push(c);
    });
    named.concat(mentioned).forEach((c) => listEl.appendChild(cards.get(c.name)));
    countEl.textContent = shown
      ? t("cmd.count").replace("{n}", shown).replace("{total}", commands.length)
      : t("cmd.none");
  }

  function openFromHash() {
    const name = decodeURIComponent(window.location.hash.slice(1));
    const d = name && cards.get(name);
    if (!d) return;
    d.hidden = false;
    d.open = true;
    d.scrollIntoView({ block: "start", behavior: "instant" });
  }

  function applyLanguage(next) {
    lang = next === "tr" ? "tr" : "en";
    document.documentElement.lang = lang;
    const tr = (window.RBS_I18N && window.RBS_I18N.tr) || {};
    document.querySelectorAll("[data-lang-btn]").forEach((b) => {
      b.setAttribute("aria-pressed", b.getAttribute("data-lang-btn") === lang ? "true" : "false");
    });
    document.querySelectorAll("[data-i18n]").forEach((node) => {
      const key = node.getAttribute("data-i18n");
      if (!node.dataset.en) node.dataset.en = node.textContent;
      node.textContent = lang === "tr" && tr[key] ? tr[key] : node.dataset.en;
    });
    document.querySelectorAll("[data-i18n-html]").forEach((node) => {
      const key = node.getAttribute("data-i18n-html");
      if (!node.dataset.en) node.dataset.en = node.innerHTML;
      node.innerHTML = lang === "tr" && tr[key] ? tr[key] : node.dataset.en;
    });
    document.querySelectorAll("[data-i18n-placeholder]").forEach((node) => {
      const key = node.getAttribute("data-i18n-placeholder");
      if (!node.dataset.en) node.dataset.en = node.placeholder;
      node.placeholder = lang === "tr" && tr[key] ? tr[key] : node.dataset.en;
    });
    if (commands.length) {
      cards.forEach((d, name) => {
        const c = commands.find((x) => x.name === name);
        d.querySelectorAll(".cmd-badge").forEach((b, i) => {
          const key = i ? "cmd.effect" : "cmd.scope";
          b.title = t(key) + ": " + (i ? c.effect : c.scope);
          b.querySelector(".cmd-badge-key").textContent = t(key);
        });
        if (d.open) renderBody(c, d.querySelector(".cmd-body"));
      });
      apply();
    }
    try {
      localStorage.setItem("rbs_site_lang", lang);
    } catch (_) {
      // Ignore storage error
    }
  }

  document.querySelectorAll("[data-lang-btn]").forEach((b) => {
    b.addEventListener("click", () => applyLanguage(b.getAttribute("data-lang-btn")));
  });

  const params = new URLSearchParams(window.location.search);
  let initial = params.get("lang");
  if (initial !== "tr" && initial !== "en") {
    try {
      initial = localStorage.getItem("rbs_site_lang") || "en";
    } catch (_) {
      initial = "en";
    }
  }
  applyLanguage(initial);
  if (params.get("q")) queryEl.value = params.get("q");

  fetch("./commands.json")
    .then((r) => {
      if (!r.ok) throw new Error(String(r.status));
      return r.json();
    })
    .then((data) => {
      commands = data;
      const groups = new Set();
      const frag = document.createDocumentFragment();
      commands.forEach((c) => {
        c._hay = haystack(c);
        groups.add(c.name.split(".")[0]);
        const d = card(c);
        cards.set(c.name, d);
        frag.appendChild(d);
      });
      listEl.appendChild(frag);
      Array.from(groups)
        .sort()
        .forEach((g) => groupEl.appendChild(new Option(g, g)));
      queryEl.addEventListener("input", apply);
      groupEl.addEventListener("change", apply);
      window.addEventListener("hashchange", openFromHash);
      apply();
      openFromHash();
    })
    .catch(() => {
      errorEl.hidden = false;
    });
})();

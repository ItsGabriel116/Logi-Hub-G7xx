// Logi Hub — interface. Fala com o backend pelos comandos Tauri (run_cli, start_audio, ...).
const invoke = window.__TAURI__.core.invoke;
const $  = s => document.querySelector(s);          // UM elemento (ou null)
const $$ = s => [...document.querySelectorAll(s)];  // LISTA de elementos
const cli = args => invoke("run_cli", { args });
const esc = s => String(s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

/* ---------- utilidades ---------- */
let toastTimer;
function toast(msg) {
  const t = $("#toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 3200);
}
function fill(el) {                                  // preenchimento azul do slider
  const min = +el.min, max = +el.max;
  el.style.setProperty("--p", ((el.value - min) / (max - min)) * 100 + "%");
}
function debounce(fn, ms) {
  let t;
  return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
}
function fmtValue(n, unit) {
  n = Number(n);
  if (unit === "dB") return (n > 0 ? "+" : "") + n.toFixed(1) + " dB";
  if (unit === ":1") return n.toFixed(1) + ":1";
  if (unit === "Hz" || unit === "ms") return Math.round(n) + " " + unit;
  if (unit === "%") return Math.round(n) + "%";
  return Number.isInteger(n) ? String(n) : n.toFixed(1);
}

/* ---------- navegação ---------- */
const HOME_PAGES = ["home", "settings"];
const MOUSE_PAGES = ["mouse-sens", "mouse-buttons", "mouse-light"];
const loaders = {
  voice: () => { loadVoice(); loadPresets(); },
  effects: loadParams,
  presets: loadPresets,
  equalizer: loadEq,
  lights: loadLights,
  headset: loadHeadset,
  "mouse-sens": loadMouse,
  "mouse-buttons": loadMouse,
  "mouse-light": loadMouse,
};
function go(page) {
  $$(".page").forEach(x => x.classList.toggle("active", x.id === page));
  $$("nav button").forEach(x => x.classList.toggle("active", x.dataset.page === page));
  const home = HOME_PAGES.includes(page);
  document.body.classList.toggle("mode-home", home);
  document.body.classList.toggle("mode-device", !home);
  const mouse = MOUSE_PAGES.includes(page);
  document.body.classList.toggle("dev-mouse", mouse);
  document.body.classList.toggle("dev-headset", !mouse);
  if (loaders[page]) loaders[page]();
}
$$("[data-go]").forEach(b => b.onclick = () => go(b.dataset.go));
$$("nav button").forEach(b => b.onclick = () => go(b.dataset.page));

/* ---------- status do dongle ---------- */
async function refresh() {
  const dot = $("#dot"), hero = $("#hero-status");
  try {
    const out = await cli(["status"]);
    $("#diagnostic").textContent = out;
    hero.textContent = "Conectado"; hero.className = "state ok";
    dot.style.background = "#4fd69a";
    const bat = out.match(/Bateria\s+(\d+)%/);
    $("#dev-sub").textContent = bat ? "Bateria " + bat[1] + "%" : "Blue VO!CE";
  } catch (e) {
    $("#diagnostic").textContent = String(e);
    hero.textContent = "Verifique o dongle USB"; hero.className = "state bad";
    dot.style.background = "#d2a34d";
    $("#dev-sub").textContent = "Blue VO!CE";
  }
  updateAudio();
}
$("#refresh").onclick = () => { refresh(); refreshMouseCard(); };
$("#refresh2").onclick = () => { refresh(); loadHeadset(); };

/* ---------- microfone virtual (barra lateral) ---------- */
const AUDIO_LABEL = { ATIVO: "Ativo", INICIANDO: "Iniciando…", AGUARDANDO: "Aguardando", ENCERRADO: "Falhou", PARADO: "Parado" };
const RUNNING = ["ATIVO", "INICIANDO", "AGUARDANDO"];
async function updateAudio() {
  try {
    const raw = await invoke("audio_status");
    const parts = raw.split("\n"), state = parts.shift().split(" ")[0], detail = parts.join("\n").trim();
    const running = RUNNING.includes(state);
    $("#audio-state").textContent = AUDIO_LABEL[state] || state;
    $("#audio-state").style.color = state === "ATIVO" ? "#4fd69a" : state === "ENCERRADO" ? "#ff7777" : "";
    $("#audio-chip").hidden = state !== "ATIVO";
    $("#audio-desc").textContent = state === "ATIVO"
      ? (detail.includes("monitoramento ativo:")
          ? "Blue VO!CE ativo: áudio processado enviado ao VB-CABLE e ao G733."
          : "Blue VO!CE ativo: áudio processado enviado ao VB-CABLE.")
      : (detail.slice(-900) || "Inicie o processamento para enviar o Blue VO!CE ao VB-CABLE.");
    $("#audio-toggle").textContent = running ? "Encerrar áudio" : "Iniciar áudio";
  } catch (e) {
    $("#audio-state").textContent = "Erro";
    $("#audio-desc").textContent = String(e);
  }
}
const audioState = async () => (await invoke("audio_status")).split("\n")[0].split(" ")[0];
$("#audio-toggle").onclick = async () => {
  try {
    const state = await audioState();
    toast(RUNNING.includes(state)
      ? await invoke("stop_audio")
      : await invoke("start_audio", { monitor: $("#monitor-enabled").checked }));
    await updateAudio();
  } catch (e) { toast(String(e)); }
};

/* ---------- iniciar com o Windows ---------- */
// O Windows inicia "logihub voice run --background" (com --monitor G733 se "Monitorar minha voz" estiver ligado).
const autostartEl = $("#autostart-enabled"), monitorEl = $("#monitor-enabled");
const monitorArgs = () => monitorEl.checked ? ["--monitor", "G733"] : [];
const registerAutostart = () => cli(["voice", "install", "--no-start", ...monitorArgs()]);
let autostartBusy = false;
async function restartAudio() {
  await invoke("stop_audio");
  return invoke("start_audio", { monitor: monitorEl.checked });
}
async function loadAutostart() {
  try {
    const s = await cli(["voice", "autostart"]);
    const on = /inicialização:\s*ligada/i.test(s);
    autostartEl.checked = on;
    if (on) monitorEl.checked = /monitoramento:\s*ligado/i.test(s);
  } catch (e) { console.warn(e); }
}
autostartEl.onchange = async () => {
  if (autostartBusy) { autostartEl.checked = !autostartEl.checked; return; }
  autostartBusy = true;
  const want = autostartEl.checked;
  try {
    if (want) {
      await registerAutostart();
      await restartAudio();   // já deixa rodando agora, com o monitoramento escolhido
      toast("Vai iniciar com o Windows" + (monitorEl.checked ? ", com monitoramento de voz" : ""));
    } else {
      await cli(["voice", "uninstall"]);
      toast("Removido da inicialização do Windows");
    }
  } catch (e) { toast(String(e)); await loadAutostart(); }
  finally { autostartBusy = false; updateAudio(); }
};
monitorEl.onchange = async () => {
  if (!autostartEl.checked || autostartBusy) return;   // sem a opção ligada, vale na próxima vez que iniciar o áudio
  autostartBusy = true;
  try {
    await registerAutostart();   // a inicialização do Windows passa a usar o novo ajuste
    if (RUNNING.includes(await audioState())) await restartAudio();
    toast("Monitoramento " + (monitorEl.checked ? "ligado" : "desligado") + ", inclusive ao iniciar com o Windows");
  } catch (e) { toast(String(e)); await loadAutostart(); }
  finally { autostartBusy = false; updateAudio(); }
};

/* ---------- Voz ---------- */
let presetCache = [];   // [{id, name, about}]
async function loadVoice() {
  try {
    const s = await cli(["voice", "show"]);
    const off = s.toLowerCase().includes("desligado");
    $("#voice-state").textContent = off ? "Desligado" : "Ligado";
    const m = s.match(/preset:\s*(.+)$/im);
    $("#voice-preset").textContent = m ? "Preset: " + m[1].trim() : s;
    $("#voice-enabled").checked = !off;
    markPresets(m ? m[1].trim() : "");
  } catch (e) {
    $("#voice-state").textContent = "Indisponível";
    $("#voice-preset").textContent = String(e);
  }
}
$("#voice-enabled").onchange = async e => {
  try { await cli(["voice", e.target.checked ? "on" : "off"]); loadVoice(); toast("Estado do Blue VO!CE atualizado"); }
  catch (x) { e.target.checked = !e.target.checked; toast(String(x)); }
};

function parsePresets(text) {
  const lines = text.split("\n"), out = [];
  for (let i = 0; i < lines.length; i++) {
    const m = lines[i].match(/^ {2}(\S+) {2,}(.+)$/);
    if (!m) continue;
    const next = lines[i + 1] || "";
    out.push({ id: m[1], name: m[2].trim(), about: /^\s{10,}\S/.test(next) ? next.trim() : "Preset Blue VO!CE" });
  }
  return out;
}
async function loadPresets() {
  try {
    presetCache = parsePresets(await cli(["voice", "presets"]));
    for (const box of [$("#voice-presets"), $("#preset-list")]) {
      box.innerHTML = "";
      presetCache.forEach(p => {
        const b = document.createElement("button");
        b.dataset.name = p.name;
        b.innerHTML = "<strong>" + esc(p.name) + "</strong><small>" + esc(p.about) + "</small>";
        b.onclick = async () => {
          try { await cli(["voice", "preset", p.id]); toast("Preset aplicado: " + p.name); loadVoice(); loadParams(); }
          catch (e) { toast(String(e)); }
        };
        box.append(b);
      });
    }
    loadVoice();
  } catch (e) {
    $("#voice-presets").textContent = String(e);
    $("#preset-list").textContent = String(e);
  }
}
function markPresets(active) {
  $$("#voice-presets button, #preset-list button").forEach(b => b.classList.toggle("sel", b.dataset.name === active));
}

/* ---------- Efeitos ---------- */
// [parâmetro, rótulo, mín, máx, passo, unidade] — as faixas são as do backend (bluevoice/params.rs)
const FX = [
  { t: "Nível de saída", d: "Volume final do microfone, depois de todos os efeitos.",
    s: [["micopt.volume", "Volume", -30, 0, 0.1, "dB"]] },
  { t: "Filtro passa-altas", d: "Remove estrondos, estouros de respiração e batidas na mesa abaixo da frequência de corte.",
    on: "dpop.enable", s: [["dpop.freq", "Corte", 20, 300, 1, "Hz"]] },
  { t: "Redução de ruído", d: "Reduz ruídos constantes de fundo, como ventoinhas e zumbido.",
    on: "nr.enable", s: [["nr.attenuation_max", "Redução máxima", -30, 0, 0.5, "dB"], ["nr.sensitivity", "Sensibilidade", 0, 30, 0.1, ""],
      ["nr.bias", "Bias", 0, 10, 0.1, ""], ["nr.release", "Release", 10, 1000, 1, "ms"]] },
  { t: "Noise gate", d: "Abaixa o microfone quando você não está falando.",
    on: "exp.enable", s: [["exp.thresh", "Threshold", -80, 0, 0.5, "dB"], ["exp.ratio", "Ratio", 1, 20, 0.5, ":1"],
      ["exp.attenuation_max", "Atenuação máxima", -60, 0, 0.5, "dB"], ["exp.attack", "Attack", 0.1, 100, 0.1, "ms"], ["exp.release", "Release", 10, 2000, 1, "ms"]] },
  { t: "Equalizador de voz", d: "Modela graves, médios e agudos da sua voz.",
    on: "veq.enable", s: [["veq.low_gain", "Graves", -15, 15, 0.5, "dB"], ["veq.low_freq", "Frequência dos graves", 40, 600, 1, "Hz"],
      ["veq.mid_gain", "Médios", -15, 15, 0.5, "dB"], ["veq.mid_freq", "Frequência dos médios", 200, 4000, 1, "Hz"],
      ["veq.high_gain", "Agudos", -15, 15, 0.5, "dB"], ["veq.high_freq", "Frequência dos agudos", 1500, 12000, 10, "Hz"]] },
  { t: "De-esser", d: "Reduz sons de “s” e “ch” excessivamente agudos.",
    on: "des.enable", s: [["des.thresh", "Threshold", -30, 10, 0.5, "dB"], ["des.ratio", "Ratio", 1, 20, 0.5, ":1"], ["des.freq", "Frequência", 2000, 12000, 10, "Hz"]] },
  { t: "Compressor", d: "Controla as variações de volume da voz.",
    on: "comp.enable", s: [["comp.thresh", "Threshold", -60, 0, 0.5, "dB"], ["comp.ratio", "Ratio", 1, 30, 0.5, ":1"],
      ["comp.makeup", "Ganho de compensação", 0, 20, 0.5, "dB"], ["comp.attack", "Attack", 0.1, 200, 0.1, "ms"], ["comp.release", "Release", 10, 2000, 1, "ms"]] },
  { t: "Limitador", d: "Evita estouros: sempre ativo, no fim da cadeia.",
    s: [["lim.boost", "Ganho", -20, 24, 0.5, "dB"], ["lim.attack", "Attack", 0.1, 100, 0.1, "ms"], ["lim.release", "Release", 10, 1000, 1, "ms"]] },
];
function buildEffects() {
  $("#fx").innerHTML = FX.map(f => `
    <article class="card">
      <div class="card-h"><div><h3>${esc(f.t)}</h3><p class="desc">${esc(f.d)}</p></div>
        ${f.on ? `<label class="switch"><input type="checkbox" data-param="${f.on}"><i></i></label>` : ""}</div>
      ${f.s.map(([n, l, lo, hi, st, u]) => `
        <div class="slider-row"><span>${esc(l)}</span>
          <input type="range" min="${lo}" max="${hi}" step="${st}" value="${lo}" data-param="${n}" data-unit="${u}">
          <output>—</output></div>`).join("")}
    </article>`).join("");

  $$("#fx input[type=range]").forEach(el => {
    const out = el.parentElement.querySelector("output");
    const apply = debounce(async () => {
      try { await cli(["voice", "set", el.dataset.param, el.value]); }
      catch (e) { toast(String(e)); loadParams(); }
    }, 250);
    el.oninput = () => { fill(el); out.textContent = fmtValue(el.value, el.dataset.unit); apply(); };
    fill(el);
  });
  $$("#fx input[type=checkbox]").forEach(el => el.onchange = async () => {
    try { await cli(["voice", "set", el.dataset.param, el.checked ? "on" : "off"]); }
    catch (e) { el.checked = !el.checked; toast(String(e)); }
  });
}
async function loadParams() {
  try {
    const s = await cli(["voice", "params"]);
    s.split("\n").forEach(line => {
      const m = line.match(/^\s*([\w.]+)\s+(-?[\d.]+|on|off)\b/i);
      if (!m) return;
      const el = document.querySelector(`#fx [data-param="${m[1]}"]`);
      if (!el) return;
      if (el.type === "checkbox") el.checked = m[2].toLowerCase() === "on" || (m[2].toLowerCase() !== "off" && Number(m[2]) !== 0);
      else {
        el.value = m[2]; fill(el);
        el.parentElement.querySelector("output").textContent = fmtValue(el.value, el.dataset.unit);
      }
    });
  } catch (e) { console.warn(e); }
}
$("#reset-params").onclick = async () => {
  try { await cli(["voice", "reset"]); toast("Parâmetros voltaram ao neutro"); loadParams(); loadVoice(); }
  catch (e) { toast(String(e)); }
};

/* ---------- Microfone ---------- */
$("#devices").onclick = async () => {
  const pre = $("#device-list");
  pre.hidden = false;
  try { pre.textContent = await cli(["voice", "devices"]); } catch (e) { pre.textContent = String(e); }
};
$("#svc-restart").onclick = async () => {
  try { await invoke("stop_audio"); toast(await invoke("start_audio", { monitor: $("#monitor-enabled").checked })); updateAudio(); }
  catch (e) { toast(String(e)); }
};
$("#svc-stop").onclick = async () => {
  try { toast(await invoke("stop_audio")); updateAudio(); } catch (e) { toast(String(e)); }
};

/* ---------- Equalizador ---------- */
let eqGains = [], eqBands = [];
function parseEq(text) {
  const bands = [], gains = [];
  text.split("\n").forEach(l => {
    const m = l.match(/^\s*([\d.]+k?)\s+Hz\s+([+-]?\d+)\s+dB/);
    if (m) { bands.push(m[1]); gains.push(parseInt(m[2], 10)); }
  });
  return { preset: (text.match(/^Preset:\s*(.+)$/m) || [])[1] || "", bands, gains };
}
function drawEqBands() {
  const box = $("#eq-bands");
  box.innerHTML = eqBands.map((b, i) => `
    <div class="eq-band"><output>${eqGains[i] > 0 ? "+" : ""}${eqGains[i]}</output>
      <input type="range" min="-12" max="12" step="1" value="${eqGains[i]}" data-band="${i}"><label>${esc(b)}</label></div>`).join("");
  const send = debounce(async () => {
    try { await cli(["eq", "set", eqGains.join(",")]); loadEq(false); }
    catch (e) { toast(String(e)); loadEq(); }
  }, 300);
  $$("#eq-bands input").forEach(el => {
    fill(el);
    el.oninput = () => {
      const i = +el.dataset.band, v = parseInt(el.value, 10);
      eqGains[i] = v; fill(el);
      el.parentElement.querySelector("output").textContent = (v > 0 ? "+" : "") + v;
      send();
    };
  });
}
async function loadEq(redraw = true) {
  try {
    const text = await cli(["eq"]);
    const { preset, bands, gains } = parseEq(text);
    if (!bands.length) throw new Error("Não consegui ler o equalizador.");
    eqBands = bands; eqGains = gains;
    $("#eq-state").textContent = preset || "Personalizado";
    $("#eq-desc").textContent = text.includes("não instalado") ? "Equalizer APO não instalado. Clique em Configurar para instalar."
      : gains.every(g => g === 0) ? "O som chega ao headset sem alterações." : "Curva aplicada pelo Equalizer APO.";
    if (redraw) drawEqBands();
    $$("#eq-presets button").forEach(b => b.classList.toggle("sel", b.dataset.name === preset));
  } catch (e) {
    $("#eq-state").textContent = "Indisponível";
    $("#eq-desc").textContent = String(e);
  }
  if (!$("#eq-presets").children.length) loadEqPresets();
}
async function loadEqPresets() {
  try {
    const text = await cli(["eq", "presets"]);
    const box = $("#eq-presets");
    box.innerHTML = "";
    text.split("\n").forEach(l => {
      const m = l.match(/^\s*(.+?)\s{2,}\[(.*)\]\s*$/);
      if (!m) return;
      const name = m[1].trim(), b = document.createElement("button");
      b.dataset.name = name; b.className = "plain";
      b.innerHTML = "<strong>" + esc(name) + "</strong>";
      b.onclick = async () => {
        try { await cli(["eq", "preset", name]); toast("Equalizador: " + name); loadEq(); }
        catch (e) { toast(String(e)); }
      };
      box.append(b);
    });
    $$("#eq-presets button").forEach(b => b.classList.toggle("sel", b.dataset.name === $("#eq-state").textContent));
  } catch (e) { console.warn(e); }
}
$("#eq-setup").onclick = async () => {
  try { toast((await cli(["eq", "install"])).trim()); } catch (e) { toast(String(e)); }
};
$("#eq-flat").onclick = async () => {
  try { await cli(["eq", "flat"]); toast("Equalizador zerado"); loadEq(); } catch (e) { toast(String(e)); }
};

/* ---------- Iluminação ---------- */
const brightness = $("#light-brightness");
brightness.oninput = () => { fill(brightness); brightness.parentElement.querySelector("output").textContent = brightness.value + "%"; };
fill(brightness);
async function loadLights() {
  try { $("#light-output").textContent = await cli(["lights"]); } catch (e) { $("#light-output").textContent = String(e); }
}
$$("[data-light]").forEach(b => b.onclick = async () => {
  const kind = b.dataset.light, args = ["lights", kind];
  if (kind === "static" || kind === "breathe") args.push($("#light-color").value.slice(1));
  if (kind !== "off") args.push("--brightness", brightness.value);
  if ($("#light-zone").value !== "todas") args.push("--zone", $("#light-zone").value);
  try {
    $("#light-output").textContent = await cli(args);
    await refreshWatchProfile();
  } catch (e) { $("#light-output").textContent = String(e); }
});

/* ---------- Headset ---------- */
const sidetone = $("#sidetone");
const sendSidetone = debounce(async () => {
  try { await cli(["sidetone", sidetone.value]); } catch (e) { toast(String(e)); }
}, 300);
sidetone.oninput = () => { fill(sidetone); sidetone.parentElement.querySelector("output").textContent = sidetone.value + "%"; sendSidetone(); };
fill(sidetone);
$("#autooff").onchange = async e => {
  try { toast("Auto-desligar: " + (await cli(["autooff", e.target.value]))); } catch (x) { toast(String(x)); }
};
async function loadHeadset() {
  try {
    const st = await cli(["sidetone"]), n = parseInt(st, 10);
    if (!isNaN(n)) { sidetone.value = n; fill(sidetone); sidetone.parentElement.querySelector("output").textContent = n + "%"; }
  } catch (e) { console.warn(e); }
  try {
    $("#battery-text").textContent = (await cli(["battery"])).trim().replace(/\s+/g, " ");
  } catch (e) { $("#battery-text").textContent = "indisponível"; }
  try {
    const t = await cli(["autooff"]), m = t.match(/(\d+)/), v = m ? m[1] : "0";
    const sel = $("#autooff");
    if (![...sel.options].some(o => o.value === v)) sel.add(new Option(v + " min", v));
    sel.value = v;
  } catch (e) { console.warn(e); }
  updateWatch();
}

/* ---------- restaurar LED ao reconectar ---------- */
// Ligado = registrado para iniciar com o Windows e rodando agora; desligado = removido e encerrado.
let watchBusy = false;
async function updateWatch() {
  if (watchBusy) return;
  try { $("#watch-enabled").checked = await invoke("watch_status"); } catch (e) { console.warn(e); }
}
$("#watch-enabled").onchange = async e => {
  const want = e.target.checked;
  watchBusy = true;
  try {
    if (want) {
      await cli(["install", "--no-start"]);
      toast(await invoke("start_watch"));
    } else {
      try { await cli(["uninstall"]); } catch (_) { /* não estava registrado */ }
      toast(await invoke("stop_watch"));
    }
  } catch (x) { e.target.checked = !want; toast(String(x)); }
  finally { watchBusy = false; await updateWatch(); }
};
async function refreshWatchProfile() {
  if (!$("#watch-enabled").checked) return;
  try {
    watchBusy = true;
    await invoke("stop_watch"); await invoke("start_watch");
  }
  catch (e) { toast("LED atualizado, mas não foi possível reiniciar o monitor: " + String(e)); }
  finally { watchBusy = false; await updateWatch(); }
}

/* ---------- bandeja do sistema ---------- */
$("#tray-enabled").onchange = async e => {
  try { await invoke("set_tray_setting", { enabled: e.target.checked }); toast(e.target.checked ? "Fechar ou minimizar envia para a bandeja" : "Fechar encerra o aplicativo"); }
  catch (x) { e.target.checked = !e.target.checked; toast(String(x)); }
};
async function loadTray() {
  try { $("#tray-enabled").checked = await invoke("get_tray_setting"); } catch (e) { console.warn(e); }
}

/* ---------- atualização pelo release do GitHub ---------- */
let updateInfo = null;

// "* Título by @autor in https://..." → "• Título" (as notas vêm do texto gerado pelo GitHub)
function cleanNotes(raw) {
  const lines = String(raw || "").split("\n");
  const end = lines.findIndex(l => /^##\s+New Contributors/i.test(l) || /^\*\*Full Changelog/i.test(l));
  return (end < 0 ? lines : lines.slice(0, end))
    .filter(l => /^\*\s+/.test(l))
    .map(l => "• " + l.replace(/^\*\s+/, "").replace(/\s+by\s+@\S+\s+in\s+\S+\s*$/, ""))
    .join("\n");
}

// Escolhas do usuário (guardadas no WebView, que o app mantém entre aberturas).
const UPDATE_SNOOZE_MS = 24 * 60 * 60 * 1000;
function updateChoice() {
  try { return { skip: localStorage.getItem("update.skip") || "", until: Number(localStorage.getItem("update.snoozeUntil")) || 0 }; }
  catch (_) { return { skip: "", until: 0 }; }
}
function saveUpdateChoice(key, value) { try { localStorage.setItem(key, String(value)); } catch (_) { /* sem armazenamento: volta a avisar */ } }
// O aviso automático só aparece se a versão não foi pulada e o "lembrar depois" já venceu.
function shouldNotify(latest, choice, now) { return choice.skip !== latest && now >= choice.until; }

function hideUpdateModal() { $("#update-modal").hidden = true; }

function openUpdateModal() {
  if (!updateInfo) return;
  $("#update-modal-text").textContent = "A versão " + updateInfo.latest + " está disponível. Você usa a " + updateInfo.current + ".";
  $("#update-notes").textContent = cleanNotes(updateInfo.notes);
  $("#update-error").hidden = true;
  $("#update-confirm").disabled = false;
  $("#update-cancel").disabled = false;
  $("#update-skip").disabled = false;
  $("#update-confirm").textContent = "Atualizar agora";
  $("#update-modal").hidden = false;
}

async function checkUpdate(manual) {
  const status = $("#update-status");
  if (manual) { status.textContent = "Verificando…"; $("#update-check").disabled = true; }
  try {
    const info = await invoke("check_update");
    updateInfo = info.available ? info : null;
    const notify = !!updateInfo && (manual || shouldNotify(info.latest, updateChoice(), Date.now()));
    $("#update-banner").hidden = !notify;
    if (notify) $("#update-banner-text").textContent = "Nova versão " + info.latest + " disponível (você usa a " + info.current + ").";
    status.textContent = !info.available ? "Você usa a versão mais recente (" + info.current + ")."
      : "Versão " + info.latest + " disponível" + (notify ? "." : " (aviso adiado ou versão pulada; use “Verificar agora” para atualizar).");
    if (manual && info.available) openUpdateModal();
  } catch (e) {
    if (manual) status.textContent = String(e); else console.warn(e);
  } finally {
    $("#update-check").disabled = false;
  }
}

$("#update-check").onclick = () => checkUpdate(true);
$("#update-banner-open").onclick = openUpdateModal;
$("#update-cancel").onclick = () => {
  saveUpdateChoice("update.snoozeUntil", Date.now() + UPDATE_SNOOZE_MS);
  $("#update-banner").hidden = true;
  hideUpdateModal();
  toast("Aviso de atualização adiado por 24 horas");
};
$("#update-skip").onclick = () => {
  if (updateInfo) saveUpdateChoice("update.skip", updateInfo.latest);
  $("#update-banner").hidden = true;
  hideUpdateModal();
  toast("Versão " + (updateInfo ? updateInfo.latest : "") + " pulada. Aviso de novo só numa versão mais nova");
};
$("#update-modal").addEventListener("click", e => { if (e.target.id === "update-modal" && !$("#update-cancel").disabled) hideUpdateModal(); });
$("#update-confirm").onclick = async () => {
  $("#update-confirm").disabled = true;
  $("#update-cancel").disabled = true;
  $("#update-skip").disabled = true;
  $("#update-confirm").textContent = "Atualizando…";
  $("#update-error").hidden = true;
  // Para o que o app mantém em segundo plano antes de trocar os arquivos.
  for (const stop of ["stop_audio", "stop_watch", "stop_mouse_watch"]) { try { await invoke(stop); } catch (_) { /* não estava rodando */ } }
  try {
    await invoke("install_update"); // se der certo, o app se fecha e a versão nova abre
  } catch (e) {
    $("#update-error").textContent = String(e);
    $("#update-error").hidden = false;
    $("#update-confirm").disabled = false;
    $("#update-cancel").disabled = false;
    $("#update-skip").disabled = false;
    $("#update-confirm").textContent = "Tentar de novo";
  }
};

/* ---------- início ---------- */
buildEffects();
go("home");
invoke("app_version").then(v => { $("#app-version").textContent = v; }).catch(() => { $("#app-version").textContent = "?"; });
setTimeout(() => checkUpdate(false), 4000);
setInterval(() => checkUpdate(false), 6 * 60 * 60 * 1000);
refresh();
// Se o programa mudou de pasta (ou veio de uma versão antiga), refaz as entradas de inicialização antes de ler o estado.
cli(["repair"]).then(out => { if (out.trim()) toast("Inicialização com o Windows atualizada"); }).catch(() => {}).finally(loadAutostart);
loadTray();
updateWatch();
setInterval(updateAudio, 2500);
setInterval(updateWatch, 4000);


/* ---------- Mouse G703 ---------- */
const mouseCli = args => cli(["mouse", ...args]);
async function mouseInfo() { return JSON.parse(await mouseCli(["status", "--json"])); }
async function refreshMouseCard() {
  const el = $("#mouse-status");
  try { await mouseInfo(); el.textContent = "Conectado"; el.className = "state ok"; }
  catch (e) { el.textContent = "Ligue o mouse ou o receptor"; el.className = "state bad"; }
}

let mouseData = null;                 // última leitura do mouse
let draft = null;                     // níveis em edição: { levels:[5], def, shift }
let lastOn = [];                      // último DPI de cada nível, para religar
const LEVELS = 5;
const clampDpi = v => {
  const lo = mouseData?.dpi_min || 100, hi = mouseData?.dpi_max || 25600, st = mouseData?.dpi_step || 50;
  v = Math.min(hi, Math.max(lo, Number(v) || lo));
  return lo + Math.round((v - lo) / st) * st;
};

async function loadMouse() {
  try {
    const m = mouseData = await mouseInfo();
    $("#mouse-sub").textContent = m.name + " · " + m.connection;
    $("#mouse-dev-sub").textContent = m.battery_text ? "Bateria " + m.battery_text : "Mouse";
    $("#mouse-dot").style.background = "#4fd69a";
    $("#mouse-profile").textContent = m.profile ? "Perfil " + m.profile : "—";
    $("#mouse-profile-sub").textContent = "Memória do mouse · " + m.connection;
    const dpi = $("#mouse-dpi");
    if (m.dpi_min) { dpi.min = m.dpi_min; dpi.max = m.dpi_max; dpi.step = m.dpi_step || 50; }
    if (m.dpi) { dpi.value = m.dpi; dpi.nextElementSibling.textContent = m.dpi; }
    fill(dpi);
    draft = { levels: m.levels.slice(), def: (m.default_level || 1) - 1, shift: (m.shift_level || 1) - 1 };
    lastOn = draft.levels.map((v, i) => v || [800, 1600, 3200, 6400, 12000][i]);
    renderLevels();
    const rate = $("#mouse-rate");
    rate.innerHTML = m.rates.map(r => '<option value="' + r + '">' + r + " Hz (" + (1000 / r) + " ms)</option>").join("");
    if (m.rate) rate.value = m.rate;
    $("#mouse-battery").textContent = m.battery_text || "—";
    $("#mouse-conn").textContent = m.connection;
    $$(".wire-note").forEach(n => n.hidden = !!m.wired);
    $("#mouse-led-off").disabled = !m.wired;
    $("#mouse-diagnostic").textContent = JSON.stringify(m, null, 2);
    renderZones();
    initButtons();
    $("#mouse-status").textContent = "Conectado"; $("#mouse-status").className = "state ok";
  } catch (e) {
    $("#mouse-diagnostic").textContent = String(e);
    $("#mouse-dot").style.background = "#d2a34d";
    $("#mouse-status").textContent = "Ligue o mouse ou o receptor"; $("#mouse-status").className = "state bad";
  }
  loadMouseWatch();
}

/* --- níveis de DPI --- */
function levelsDirty() {
  const m = mouseData; if (!m || !draft) return false;
  return draft.levels.some((v, i) => v !== m.levels[i]) || draft.def !== (m.default_level || 1) - 1 || draft.shift !== (m.shift_level || 1) - 1;
}
function markDirty() {
  const d = levelsDirty(), wired = !!mouseData?.wired;
  $("#levels-save").disabled = !d || !wired; $("#levels-discard").disabled = !d;
  $("#levels-note").textContent = d ? (wired ? "Alterações ainda não gravadas no mouse." : "Conecte o cabo USB para gravar.") : "";
}
function ensureValidSlots() {
  const on = draft.levels.map((v, i) => v ? i : -1).filter(i => i >= 0);
  if (!on.length) return false;
  if (!draft.levels[draft.def]) draft.def = on[0];
  if (!draft.levels[draft.shift]) draft.shift = on[0];
  return true;
}
function renderLevels() {
  const box = $("#level-rows"); box.innerHTML = "";
  draft.levels.forEach((v, i) => {
    const on = v > 0, shown = on ? v : lastOn[i];
    const row = document.createElement("div"); row.className = "level-row";
    row.innerHTML =
      '<label class="pick"><input type="radio" name="lvl-def"' + (draft.def === i ? " checked" : "") + (on ? "" : " disabled") + '> Nível ' + (i + 1) + '</label>' +
      '<input type="range" min="' + (mouseData.dpi_min || 100) + '" max="' + (mouseData.dpi_max || 25600) + '" step="' + (mouseData.dpi_step || 50) + '" value="' + shown + '"' + (on ? "" : " disabled") + '>' +
      '<div class="stepper"><input type="number" value="' + shown + '"' + (on ? "" : " disabled") + '><button type="button" data-d="-1">−</button><button type="button" data-d="1">+</button></div>' +
      '<label class="switch"><input type="checkbox"' + (on ? " checked" : "") + '><i></i></label>';
    const [radio, slider, num, sw] = [row.querySelector("input[type=radio]"), row.querySelector("input[type=range]"), row.querySelector("input[type=number]"), row.querySelector(".switch input")];
    const set = val => { val = clampDpi(val); slider.value = num.value = val; lastOn[i] = val; draft.levels[i] = val; fill(slider); markDirty(); };
    fill(slider);
    slider.oninput = () => set(slider.value);
    num.onchange = () => set(num.value);
    row.querySelectorAll(".stepper button").forEach(b => b.onclick = () => set(+num.value + (+b.dataset.d) * (mouseData.dpi_step || 50)));
    radio.onchange = () => { draft.def = i; markDirty(); };
    sw.onchange = () => {
      draft.levels[i] = sw.checked ? lastOn[i] : 0;
      if (!ensureValidSlots()) { draft.levels[i] = lastOn[i]; toast("Pelo menos um nível precisa ficar ligado."); }
      renderLevels(); markDirty();
    };
    box.append(row);
  });
  const sel = $("#mouse-shift");
  sel.innerHTML = draft.levels.map((v, i) => v ? '<option value="' + i + '">Nível ' + (i + 1) + " · " + v + " DPI</option>" : "").join("");
  sel.value = draft.shift;
  markDirty();
}
$("#mouse-shift").onchange = e => { draft.shift = +e.target.value; markDirty(); };
$("#levels-discard").onclick = loadMouse;
$("#levels-save").onclick = async () => {
  if (!ensureValidSlots()) return toast("Pelo menos um nível precisa ficar ligado.");
  try {
    await mouseCli(["levels", draft.levels.join(","), "--default", String(draft.def + 1), "--shift", String(draft.shift + 1)]);
    toast("Níveis gravados no mouse"); loadMouse();
  } catch (e) { toast(String(e)); }
};

/* --- botões --- */
let btnDraft = null;
const KEY_NAMES = { Enter: "enter", Escape: "esc", Backspace: "backspace", Tab: "tab", Space: "space", Minus: "minus", Equal: "equal", Insert: "insert", Home: "home", PageUp: "pageup", Delete: "delete", End: "end", PageDown: "pagedown", ArrowRight: "right", ArrowLeft: "left", ArrowDown: "down", ArrowUp: "up", PrintScreen: "printscreen" };
function keyFromEvent(e) {
  const c = e.code;
  if (/^Key[A-Z]$/.test(c)) return c.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(c)) return c.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(c)) return c.toLowerCase();
  return KEY_NAMES[c] || null;
}
function initButtons() {
  const m = mouseData;
  btnDraft = (m.buttons || []).map(b => ({ a: b.action.id, s: b.shift.id }));
  renderButtons();
}
function buttonsDirty() {
  const m = mouseData; if (!m || !btnDraft) return false;
  return (m.buttons || []).some((b, i) => btnDraft[i].a !== b.action.id || btnDraft[i].s !== b.shift.id);
}
function markButtonsDirty() {
  const d = buttonsDirty(), wired = !!mouseData?.wired;
  $("#buttons-save").disabled = !d || !wired; $("#buttons-discard").disabled = !d;
  $("#buttons-note").textContent = d ? (wired ? "Alterações ainda não gravadas no mouse." : "Conecte o cabo USB para gravar.") : "";
}
function actionSelect(b, current, onPick) {
  const sel = document.createElement("select");
  const known = (mouseData.actions || []).some(x => x.id === current.id) || (current.id || "").startsWith("key:");
  let html = "";
  if (!known) html += '<option value="__keep">' + esc(current.text) + " (mantida)</option>";
  html += (mouseData.actions || []).map(x => '<option value="' + x.id + '">' + esc(x.text) + "</option>").join("");
  if ((current.id || "").startsWith("key:")) html += '<option value="' + esc(current.id) + '">Atalho ' + esc(current.id.slice(4)) + "</option>";
  html += '<option value="__record">Atalho de teclado…</option>';
  sel.innerHTML = html;
  sel.value = current.id || "__keep";
  sel.onchange = () => {
    if (sel.value === "__record") return recordKey(sel, current, onPick);
    onPick(sel.value === "__keep" ? current.id : sel.value);
  };
  return sel;
}
function recordKey(sel, current, onPick) {
  const input = document.createElement("input");
  input.className = "key-record"; input.readOnly = true; input.placeholder = "Pressione o atalho…";
  sel.replaceWith(input); input.focus();
  const done = id => { input.removeEventListener("keydown", onKey); onPick(id); renderButtons(); };
  const onKey = e => {
    e.preventDefault();
    if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey) return done(current.id);
    if (["Control", "Shift", "Alt", "Meta", "AltGraph"].includes(e.key)) return;
    const k = keyFromEvent(e);
    if (!k) { input.value = "Tecla não suportada"; return; }
    const mods = [e.ctrlKey && "ctrl", e.shiftKey && "shift", e.altKey && "alt", e.metaKey && "super"].filter(Boolean);
    done("key:" + [...mods, k].join("+"));
  };
  input.addEventListener("keydown", onKey);
  input.onblur = () => { if (input.isConnected) renderButtons(); };
}
function renderButtons() {
  const m = mouseData, box = $("#button-rows"); if (!m || !btnDraft) return;
  box.innerHTML = "";
  if (!(m.buttons || []).length) {
    box.innerHTML = '<p class="desc">Não consegui ler os botões do perfil do mouse (ele precisa estar conectado e usar a memória interna).</p>';
    markButtonsDirty(); return;
  }
  const head = document.createElement("div");
  head.className = "button-row head"; head.innerHTML = "<span></span><span>Normal</span><span>G-Shift</span>";
  box.appendChild(head);
  m.buttons.forEach((b, i) => {
    const row = document.createElement("div"); row.className = "button-row";
    const name = document.createElement("span"); name.textContent = b.name; row.appendChild(name);
    const cur = (v, orig) => v === orig.id ? orig : { id: v, text: (m.actions.find(x => x.id === v) || {}).text || String(v).replace("key:", "Atalho ") };
    row.appendChild(actionSelect(b, cur(btnDraft[i].a, b.action), v => { btnDraft[i].a = v; markButtonsDirty(); }));
    row.appendChild(actionSelect(b, cur(btnDraft[i].s, b.shift), v => { btnDraft[i].s = v; markButtonsDirty(); }));
    box.appendChild(row);
  });
  markButtonsDirty();
}
$("#buttons-discard").onclick = loadMouse;
$("#buttons-save").onclick = async () => {
  const m = mouseData, args = ["button"];
  m.buttons.forEach((b, i) => {
    if (btnDraft[i].a !== b.action.id && btnDraft[i].a) args.push((i + 1) + "=" + btnDraft[i].a);
    if (btnDraft[i].s !== b.shift.id && btnDraft[i].s) args.push((i + 1) + ":shift=" + btnDraft[i].s);
  });
  if (args.length === 1) return;
  try { await mouseCli(args); toast("Botões gravados no mouse"); loadMouse(); } catch (e) { toast(String(e)); }
};

/* --- DPI ao vivo e taxa --- */
const dpiSlider = $("#mouse-dpi");
dpiSlider.oninput = e => { e.target.nextElementSibling.textContent = e.target.value; fill(e.target); };
dpiSlider.onchange = async e => {
  try { await mouseCli(["dpi", e.target.value]); } catch (x) { toast(String(x)); loadMouse(); }
};
$("#mouse-rate").onchange = async e => {
  try { await mouseCli(["rate", e.target.value]); toast("Taxa de " + e.target.value + " Hz"); } catch (x) { toast(String(x)); loadMouse(); }
};
$("#mouse-refresh").onclick = loadMouse;

/* --- iluminação --- */
const EFFECTS = [["desligado", "Desligado", "off"], ["fixo", "Fixo", "static"], ["respirar", "Respirar", "breathe"], ["ciclo", "Ciclo de cores", "cycle"]];
const ZONE_TITLE = { principal: "Indicador de DPI / principal", logo: "Logo" };
function renderZones() {
  const box = $("#zone-cards"); box.innerHTML = "";
  (mouseData.leds || []).forEach(z => {
    const card = document.createElement("div"); card.className = "card zone-card";
    const secs = (z.period / 1000).toFixed(1);
    card.innerHTML =
      "<h3>" + esc(ZONE_TITLE[z.zone] || z.zone) + "</h3>" +
      '<div class="row"><span>Efeito</span><select class="fx">' + EFFECTS.map(e => '<option value="' + e[0] + '"' + (e[0] === z.effect ? " selected" : "") + ">" + e[1] + "</option>").join("") + "</select></div>" +
      '<div class="row f-color"><span>Cor</span><input type="color" class="color" value="' + z.color + '"></div>' +
      '<div class="slider-row f-speed"><span>Velocidade (segundos por ciclo)</span><input type="range" class="speed" min="1" max="20" step="0.5" value="' + secs + '"><output>' + secs + " s</output></div>" +
      '<div class="slider-row f-bright"><span>Brilho (%)</span><input type="range" class="bright" min="1" max="100" step="1" value="' + z.brightness + '"><output>' + z.brightness + "%</output></div>" +
      '<div class="btn-row"><button type="button" class="secondary apply"' + (mouseData.wired ? "" : " disabled") + ">Gravar no mouse</button></div>";
    const q = s => card.querySelector(s);
    const sync = () => {
      const fx = q(".fx").value;
      q(".f-color").classList.toggle("hidden", !(fx === "fixo" || fx === "respirar"));
      q(".f-speed").classList.toggle("hidden", !(fx === "respirar" || fx === "ciclo"));
      q(".f-bright").classList.toggle("hidden", !(fx === "respirar" || fx === "ciclo"));
    };
    ["speed", "bright"].forEach(c => {
      const r = q("." + c); fill(r);
      r.oninput = () => { r.nextElementSibling.textContent = c === "speed" ? (+r.value).toFixed(1) + " s" : r.value + "%"; fill(r); };
    });
    const apply = async () => {
      const fx = EFFECTS.find(e => e[0] === q(".fx").value)[2];
      const args = ["led", fx];
      if (fx === "static" || fx === "breathe") args.push(q(".color").value.slice(1));
      args.push("--zone", z.zone, "--period", String(Math.round(q(".speed").value * 1000)), "--brightness", q(".bright").value);
      try { await mouseCli(args); toast("LED gravado no mouse"); } catch (e) { toast(String(e)); loadMouse(); }
    };
    q(".fx").onchange = sync;
    q(".apply").onclick = apply;
    sync(); box.append(card);
  });
  if (!box.children.length) box.innerHTML = '<div class="notice"><b>Sem leitura do LED</b><p>Não consegui ler o perfil do mouse. Veja o diagnóstico na página Sensibilidade.</p></div>';
}
$("#mouse-led-off").onclick = async () => {
  if (!mouseData?.wired) return toast("Conecte o cabo USB para gravar.");
  try { await mouseCli(["led", "off", "--zone", "todas"]); toast("LEDs desligados"); loadMouse(); } catch (e) { toast(String(e)); }
};

/* --- aviso de DPI (barra lateral) --- */
async function loadMouseWatch() {
  try { $("#mouse-watch").checked = await invoke("mouse_watch_status"); } catch (e) { console.warn(e); }
  try { $("#mouse-autostart").checked = /inicialização:\s*ligada/i.test(await mouseCli(["watch", "autostart"])); } catch (e) { console.warn(e); }
}
$("#mouse-watch").onchange = async e => {
  try { toast(await invoke(e.target.checked ? "start_mouse_watch" : "stop_mouse_watch")); }
  catch (x) { e.target.checked = !e.target.checked; toast(String(x)); }
};
$("#mouse-autostart").onchange = async e => {
  try {
    await mouseCli([e.target.checked ? "install" : "uninstall", ...(e.target.checked ? [] : [])]);
    $("#mouse-watch").checked = await invoke("mouse_watch_status");
    toast(e.target.checked ? "O aviso de DPI inicia com o Windows" : "Removido da inicialização");
  } catch (x) { e.target.checked = !e.target.checked; toast(String(x)); }
};
$("#mouse-toast").onclick = () => mouseCli(["toast", $("#mouse-dpi").value]).catch(e => toast(String(e)));
refreshMouseCard();

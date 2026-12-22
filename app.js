(() => {
  const CFG = window.SITE_CONFIG || {};
  const SESSION_KEY = "rustviewer_preview_unlocked_url_v4";
  const VERSION = CFG.version || "v0.2.0";

  // -------------------------------------------------------------------------
  // 1. Bilingual Dictionary (Japanese default / English switch)
  // -------------------------------------------------------------------------
  const I18N = {
    ja: {
      "meta.desc":
        "6.7 MB のネイティブ Rust 製 Windows フォトビューアー。100% は物理ピクセル等倍、フォルダ内は先読みで即切替、待機中の CPU は 0%。画像ごとのメモと AI プロンプト表示に対応。Electron・WebView は不使用です。",
      "gate.title": "テスター限定プレビュー",
      "gate.desc":
        "共有されたパスワードを入力すると、ホームページの閲覧と Windows 版テストビルドのダウンロードが可能になります。",
      "gate.submit": "ロックを解除して開く ↗",
      "gate.wrong": "パスワードが正しくありません。もう一度ご確認ください。",
      "gate.checking": "確認中...",
      "nav.bench": "実測比較",
      "nav.features": "機能",
      "nav.install": "導入手順",
      "nav.shortcuts": "操作キー",
      "nav.dl": "Download",
      "hero.title": "Windows 11 のための、<br /><em>最速・最小</em>フォトビューアー。",
      "hero.sub":
        "6.7 MB の単体 exe。4K 画像を Windows フォトの約 1/3 のメモリで表示し、待機中の CPU は 0.0%。100% 表示は物理ピクセル等倍、フォルダ内は先読みで待たずに切り替わります。画像の上に UI を一切重ねないネイティブ設計。",
      "hero.dlBtn": "Windows版をダウンロード ({v})",
      "hero.featBtn": "機能を見る →",
      "hero.offline": "テレメトリなし · ワンクリック更新",
      "hero.formatsNote":
        "* RAW（CR2 / CR3 / NEF / ARW / DNG / RAF / ORF / RW2）は埋め込みプレビューを高速表示。HEIC / HEIF・JPEG XL は Windows の画像拡張機能（Microsoft Store）が入っている場合に表示できます。",
      "kpi.ram": "4K 画像 1 枚を表示中のメモリ",
      "kpi.idle": "表示中・待機時の CPU",
      "kpi.warm": "起動中ウィンドウで次の画像を表示",
      "kpi.exe": "DLL 不要の単体 exe",
      "bench.title": "軽さは<em>実測</em>で。",
      "bench.desc":
        "同じ 3840×2160 の JPEG を各ビューアで開き、8 秒後のワーキングセットを計測しました。RustViewer は表示に要らない元解像度テクスチャを GPU から外し、縮小表示は Lanczos3 で作った等倍サイズの画像だけを使います。",
      "bench.replay": "もう一度再生 ↻",
      "bench.wpv": "Windows フォト ビューアー",
      "bench.wph": "Windows フォト",
      "bench.method":
        "Windows 11 · Ryzen 5 5600X · RTX 3070 · 1280×800 ウィンドウ · RustViewer は 4 回計測の平均（101〜113 MB）",
      "bench.note":
        "初回起動は OpenGL ドライバの初期化を含めて約 0.26 秒。2 回目以降は起動中のウィンドウへ Named Pipe でパスを渡すので、フル HD の写真なら約 20 ms で切り替わります。フォルダ内の前後 3 枚は 2 段階 LRU（上限 128 MB）で先読みし、4K 画像のフォルダでは先読み分を含めて約 150 MB です。",
      "shot.alt": "RustViewer の画面（詳細情報サイドバー）",
      "feat.title": "無駄を削いだ、<em>設計精度</em>。",
      "cat.all": "すべて",
      "f1.t": "先読みで待たずに切替",
      "f1.d":
        "次の1枚は原寸（上限に収まらない大きな写真は縮小版）で即切替、前1枚と2枚先は軽量プレビュー先読みの2段階 LRU（上限 128 MB）で 4K フォルダ閲覧時のメモリを大幅削減。起動直後の矢印キーも取りこぼさず反映します。",
      "f2.t": "100% は完全等倍＆誤差ゼロ発色",
      "f2.d":
        "専用 OpenGL 描画で全 256 階調の色ずれゼロを実現。縮小は Lanczos3、拡大はスムーズ／ニアレスト（N）、カラーピッカー（I）で座標と #HEX / RGB を下ドック表示＆ワンクリックコピー。",
      "f3.t": "UI を重ねず、2枚比較も自在",
      "f3.d":
        "操作はすべて下のドックへ。V キーでスプリット比較（境界ドラッグ）や並べて比較（同期ズーム／パン）を即切替。Shift+V で比較元を固定でき、AI 画像や画質比較に最適です。",
      "f4.t": "画像ごとのメモ",
      "f4.d":
        "Tab で開く右サイドバーに画像ごとのメモを自動保存。コピー時は 1 行目に画像のフルパスが付きます。同じフォルダの他の画像のメモも一覧でき、日本語 IME の変換中も安全に確定します。",
      "f5.t": "AI プロンプト・EXIF・カメラ RAW",
      "f5.d":
        "PNG の parameters / tEXt / iTXt、EXIF の UserComment に埋め込まれた生成プロンプトや撮影情報をワンクリックコピー。CR3 / NEF / ARW / DNG / RAF 等のカメラ RAW も高速プレビュー。",
      "f6.t": "シングル起動・関連付け・自動更新",
      "f6.d":
        "既存のウィンドウで開く（切替可）、「既定のアプリ / プログラムから開く」への登録、ゴミ箱へ移動、画像・パスのコピー。更新は GitHub Releases から SHA-256 を照合してワンクリックで入れ替えます。",
      "inst.title": "<em>3ステップ</em>ですぐに試せます。",
      "inst.s1t": "ZIP をダウンロード＆展開",
      "inst.s1d": "ZIP を任意のフォルダへ展開してください。RustViewer.exe 1 つで動きます（DLL もインストールも不要）。",
      "inst.s2t": "SmartScreen の警告を通過",
      "inst.s2d":
        "未署名ビルドのため「Windows によって PC が保護されました」と表示された場合は「詳細情報」→「実行」をクリックしてください。",
      "inst.s3t": "ドロップ表示・既定アプリ・自動更新",
      "inst.s3d":
        "画像をウィンドウへドロップして表示。右下「•••」メニューから既定のアプリへの登録、シングル起動、起動時のアップデート確認をいつでも切り替えられます。",
      "dl.sub": "Windows 10 / 11 (x64) · ポータブル ZIP",
      "dl.cta": "ZIP をダウンロード",
      "common.copy": "コピー",
      "common.copied": "コピー完了 ✓",
      "common.selected": "選択しました（Ctrl+C）",
      "sc.title": "キーボードショートカット",
      "sc.nav": "前 / 次の画像（PageUp / PageDown も可）",
      "sc.ends": "フォルダの最初 / 最後の画像",
      "sc.wheel": "カーソル位置でズーム（設定で前後切替も可）",
      "sc.fit": "全体表示 / 100%（物理ピクセル等倍）",
      "sc.zoom": "ズームイン / アウト",
      "sc.rotate": "右 / 左に 90° 回転",
      "sc.filter": "拡大補間の切替 / 透過チェッカー",
      "sc.picker": "カラーピッカー（#HEX / RGB 読取・クリックでコピー）",
      "sc.compare": "2枚比較（分割 ↔ 並列 ↔ OFF）/ 比較元に固定",
      "sc.anim": "アニメ再生・一時停止 / コマ送り",
      "sc.copy": "画像をコピー",
      "sc.path": "フルパスをコピー",
      "sc.del": "ゴミ箱へ移動して次の画像へ",
      "sc.side": "サイドバー（メモ / 詳細）を開閉",
      "footer.top": "Top ↑",
      "footer.dl": "Download",
    },
    en: {
      "meta.desc":
        "A 6.7 MB native Rust photo viewer for Windows: pixel-exact 100%, prefetched folder browsing, 0% idle CPU, per-image memos and AI prompt metadata. No Electron, no WebView.",
      "gate.title": "Private Tester Preview",
      "gate.desc":
        "Enter the shared access password to unlock the homepage and download the Windows preview build.",
      "gate.submit": "Unlock & Enter ↗",
      "gate.wrong": "Incorrect password. Please check and try again.",
      "gate.checking": "Verifying...",
      "nav.bench": "Benchmark",
      "nav.features": "Features",
      "nav.install": "Install",
      "nav.shortcuts": "Shortcuts",
      "nav.dl": "Download",
      "hero.title": "The <em>fastest, lightest</em><br />photo viewer for Windows 11.",
      "hero.sub":
        "A 6.7 MB single exe. Shows a 4K image with about a third of the memory Windows Photos uses, and sits at 0.0% CPU while idle. 100% is pixel-exact, and the next images in the folder are already decoded. Zero UI drawn over your image.",
      "hero.dlBtn": "Download for Windows ({v})",
      "hero.featBtn": "See features →",
      "hero.offline": "Zero Telemetry · 1-Click Updates",
      "hero.formatsNote":
        "* Camera RAW (CR2 / CR3 / NEF / ARW / DNG / RAF / ORF / RW2) opens fast via embedded previews. HEIC / HEIF and JPEG XL open when the matching Windows image extension (Microsoft Store) is installed.",
      "kpi.ram": "Memory with one 4K image open",
      "kpi.idle": "CPU while showing an image",
      "kpi.warm": "Next image in the running window",
      "kpi.exe": "Single exe, no DLLs",
      "bench.title": "Lightness, <em>measured</em>.",
      "bench.desc":
        "Each viewer opened the same 3840×2160 JPEG; working set was read 8 seconds later. RustViewer drops the full-resolution GPU texture when it is not needed and draws zoomed-out views from an exact-size Lanczos3 raster.",
      "bench.replay": "Replay bars ↻",
      "bench.wpv": "Windows Photo Viewer",
      "bench.wph": "Windows Photos",
      "bench.method":
        "Windows 11 · Ryzen 5 5600X · RTX 3070 · 1280×800 window · RustViewer is the mean of 4 runs (101–113 MB)",
      "bench.note":
        "A cold start takes about 0.26 s, most of it OpenGL driver initialization. After that, a new launch hands the path to the running window over a Named Pipe, so a Full HD photo appears in about 20 ms. The previous and next 3 images are prefetched with a 2-tier LRU within a 128 MB budget; in a folder of 4K images the total is about 150 MB, prefetch included.",
      "shot.alt": "RustViewer window with the details sidebar",
      "feat.title": "Every pixel, <em>intentional</em>.",
      "cat.all": "All",
      "f1.t": "Prefetch, never wait",
      "f1.d":
        "The next image decodes at full resolution (reduced if it would not fit the budget) for instant flipping while prev and next+1 prefetch as compact previews in a 2-tier 128 MB LRU—cutting 4K folder RAM sharply. Arrow keys pressed right after launch are never dropped.",
      "f2.t": "Bit-exact 100% & color picker",
      "f2.d":
        "Custom OpenGL rendering guarantees 0/256 color drift at 100% physical pixels. Lanczos3 downscaling, Smooth / Nearest (N) upscaling, and Color Picker (I) showing live (x, y), #HEX and RGB in the dock with 1-click copy.",
      "f3.t": "Zero UI overlay & 2-image compare",
      "f3.d":
        "Every control stays in the bottom dock. Press V to cycle Split-Wipe (draggable hairline) and Side-by-Side (synced zoom & pan); press Shift+V to pin a reference image—ideal for comparing edits or AI renders.",
      "f4.t": "A memo for every image",
      "f4.d":
        "Tab opens a sidebar whose memo is saved per image. Copying puts the image's full path on line 1. Notes from other images in the same folder are one tab away, and Japanese IME composition is handled safely.",
      "f5.t": "AI prompts, EXIF & Camera RAW",
      "f5.d":
        "One-click copy for AI generation prompts in PNG parameters / tEXt / iTXt or EXIF UserComment, plus camera & ICC metadata. Fast embedded JPEG preview for CR3, NEF, ARW, DNG, RAF, ORF and RW2 camera RAWs.",
      "f6.t": "Single instance, Open With, updates",
      "f6.d":
        "Open in the existing window (toggleable), register for Default Apps / Open With, move to the Recycle Bin, copy image or path. Updates come from GitHub Releases and are SHA-256 verified before a one-click swap.",
      "inst.title": "Ready in <em>three</em> steps.",
      "inst.s1t": "Download & Extract ZIP",
      "inst.s1d": "Extract the ZIP anywhere. RustViewer.exe runs on its own — no DLLs, no installer.",
      "inst.s2t": "Get Past SmartScreen",
      "inst.s2d":
        'Because preview builds are unsigned, click "More info" → "Run anyway" if Windows SmartScreen prompts on first launch.',
      "inst.s3t": "Drop, Register & Stay Updated",
      "inst.s3d":
        "Drop an image on the window to view it. The bottom-right ••• menu registers RustViewer for Default Apps and toggles single-instance mode and update checks on launch.",
      "dl.sub": "Windows 10 / 11 (x64) · Portable ZIP",
      "dl.cta": "Download ZIP",
      "common.copy": "Copy",
      "common.copied": "Copied ✓",
      "common.selected": "Selected (Ctrl+C)",
      "sc.title": "Keyboard Shortcuts",
      "sc.nav": "Previous / next image (PageUp / PageDown too)",
      "sc.ends": "First / last image in the folder",
      "sc.wheel": "Zoom around the cursor (or prev/next in settings)",
      "sc.fit": "Fit / 100% (pixel-exact)",
      "sc.zoom": "Zoom in / out",
      "sc.rotate": "Rotate 90° right / left",
      "sc.filter": "Upscale filter / transparency checkerboard",
      "sc.picker": "Color picker (live #HEX / RGB in dock, click to copy)",
      "sc.compare": "2-image compare (Split ↔ Side-by-Side ↔ Off) / pin reference",
      "sc.anim": "Play · pause / step animation frames",
      "sc.copy": "Copy image",
      "sc.path": "Copy full path",
      "sc.del": "Move to Recycle Bin and show the next image",
      "sc.side": "Toggle sidebar (memo / details)",
      "footer.top": "Top ↑",
      "footer.dl": "Download",
    },
  };

  let currentLang = localStorage.getItem("rustviewer_lang") || "ja";
  if (currentLang !== "ja" && currentLang !== "en") currentLang = "ja";

  function applyLang(lang) {
    currentLang = lang;
    localStorage.setItem("rustviewer_lang", lang);
    document.documentElement.lang = lang;
    const dict = I18N[lang];
    document.querySelector('meta[name="description"]').content = dict["meta.desc"];
    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const k = el.getAttribute("data-i18n");
      if (dict[k] !== undefined) el.textContent = dict[k].replace("{v}", VERSION);
    });
    document.querySelectorAll("[data-i18n-html]").forEach((el) => {
      const k = el.getAttribute("data-i18n-html");
      if (dict[k] !== undefined) el.innerHTML = dict[k];
    });
    document.querySelectorAll(".js-lang-toggle").forEach((b) => {
      b.textContent = lang === "ja" ? "EN" : "日本語";
    });
    // Screenshots exist in both UI languages.
    const shot = document.getElementById("app-shot");
    if (shot) {
      shot.src = `assets/shot_${lang}.webp?v=5`;
      shot.alt = dict["shot.alt"];
    }
    document.querySelectorAll(".js-lang-img").forEach((img) => {
      img.src = `${img.getAttribute("data-base")}_${lang}.webp?v=5`;
    });
  }

  document.querySelectorAll(".js-lang-toggle").forEach((b) => {
    b.addEventListener("click", () => applyLang(currentLang === "ja" ? "en" : "ja"));
  });

  // -------------------------------------------------------------------------
  // 2. Crypto Helpers & Password Gate (SHA-256 + PBKDF2 Encrypted URL)
  // -------------------------------------------------------------------------
  function hexToBytes(hex) {
    const out = new Uint8Array(hex.length / 2);
    for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
    return out;
  }
  function bytesToHex(buf) {
    return Array.from(new Uint8Array(buf))
      .map((b) => b.toString(16).padStart(2, "0"))
      .join("");
  }
  function b64ToBytes(b64) {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  async function verifyAndDecryptUrl(password) {
    const enc = new TextEncoder();
    const salt = hexToBytes(CFG.gateSaltHex);
    const pwBytes = enc.encode(password);

    const combined = new Uint8Array(salt.length + pwBytes.length);
    combined.set(salt, 0);
    combined.set(pwBytes, salt.length);
    const hashHex = bytesToHex(await crypto.subtle.digest("SHA-256", combined));
    if (hashHex !== CFG.gateHashHex) return null;

    const ct = b64ToBytes(CFG.encryptedDownloadUrlB64);
    const suffix = enc.encode(":dl");
    const dlSalt = new Uint8Array(salt.length + suffix.length);
    dlSalt.set(salt, 0);
    dlSalt.set(suffix, salt.length);

    const keyMat = await crypto.subtle.importKey("raw", pwBytes, "PBKDF2", false, ["deriveBits"]);
    const bits = await crypto.subtle.deriveBits(
      { name: "PBKDF2", salt: dlSalt, iterations: 100000, hash: "SHA-256" },
      keyMat,
      ct.length * 8
    );
    const ks = new Uint8Array(bits);
    const plain = new Uint8Array(ct.length);
    for (let i = 0; i < ct.length; i++) plain[i] = ct[i] ^ ks[i];
    return new TextDecoder().decode(plain);
  }

  function wireDownloadLinks(url) {
    if (!url) return;
    document.querySelectorAll(".js-dl-link").forEach((a) => {
      a.setAttribute("href", url);
      a.setAttribute("download", CFG.zipFilename || "RustViewer.zip");
    });
  }

  const gateOverlay = document.getElementById("password-gate");
  const gateCard = document.getElementById("gate-card");
  const gateForm = document.getElementById("gate-form");
  const gateInput = document.getElementById("gate-input");
  const gateError = document.getElementById("gate-error");
  const gateSubmit = document.getElementById("gate-submit");
  const gateEye = document.getElementById("gate-eye");

  function unlockSite(url) {
    wireDownloadLinks(url);
    document.body.classList.remove("gated");
    if (gateOverlay) gateOverlay.classList.add("hidden");
    setTimeout(runBenchmarkRace, 220);
  }

  if (!CFG.passwordGateEnabled) {
    unlockSite(CFG.publicDownloadUrl);
  } else {
    const cached = sessionStorage.getItem(SESSION_KEY);
    if (cached && cached.startsWith("https://")) {
      unlockSite(cached);
    } else if (gateInput) {
      setTimeout(() => gateInput.focus(), 60);
    }
  }

  if (gateEye && gateInput) {
    gateEye.addEventListener("click", () => {
      gateInput.type = gateInput.type === "password" ? "text" : "password";
      gateInput.focus();
    });
  }

  if (gateForm && gateInput) {
    gateForm.addEventListener("submit", async (e) => {
      e.preventDefault();
      const pw = gateInput.value.trim();
      if (!pw) return;
      gateError.textContent = "";
      gateSubmit.disabled = true;
      gateSubmit.textContent = I18N[currentLang]["gate.checking"];
      try {
        const url = await verifyAndDecryptUrl(pw);
        if (url && url.startsWith("https://")) {
          sessionStorage.setItem(SESSION_KEY, url);
          unlockSite(url);
        } else {
          gateError.textContent = I18N[currentLang]["gate.wrong"];
          gateCard.classList.remove("shake");
          void gateCard.offsetWidth;
          gateCard.classList.add("shake");
          gateInput.select();
        }
      } catch {
        gateError.textContent = I18N[currentLang]["gate.wrong"];
      } finally {
        gateSubmit.disabled = false;
        gateSubmit.textContent = I18N[currentLang]["gate.submit"];
      }
    });
  }

  // Release metadata from site-config.js
  document.querySelectorAll(".js-version").forEach((el) => (el.textContent = VERSION));
  if (CFG.zipFilename) {
    document.querySelectorAll(".js-zip-name").forEach((el) => (el.textContent = CFG.zipFilename));
  }
  if (CFG.zipSizeLabel) {
    document.querySelectorAll(".js-zip-size").forEach((el) => (el.textContent = CFG.zipSizeLabel));
  }
  if (CFG.zipSha256) {
    document.querySelectorAll(".js-sha").forEach((el) => (el.textContent = CFG.zipSha256));
  }

  // -------------------------------------------------------------------------
  // 3. Benchmark Race Bars & Feature Filter Pills
  // -------------------------------------------------------------------------
  function runBenchmarkRace() {
    const bars = document.querySelectorAll(".race-bar");
    bars.forEach((b) => {
      b.style.transition = "none";
      b.style.width = "0%";
    });
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        bars.forEach((b) => {
          b.style.transition = "width 0.95s cubic-bezier(0.22, 1, 0.36, 1)";
          b.style.width = `${b.getAttribute("data-target")}%`;
        });
      });
    });
  }

  const replayBtn = document.getElementById("replay-race");
  if (replayBtn) replayBtn.addEventListener("click", runBenchmarkRace);

  const benchSec = document.getElementById("benchmark");
  if (benchSec && "IntersectionObserver" in window) {
    let raced = false;
    new IntersectionObserver(
      (entries) => {
        if (!raced && entries.some((e) => e.isIntersecting) && !document.body.classList.contains("gated")) {
          raced = true;
          runBenchmarkRace();
        }
      },
      { threshold: 0.2 }
    ).observe(benchSec);
  }

  document.querySelectorAll("[data-filter]").forEach((pill) => {
    pill.addEventListener("click", () => {
      const cat = pill.getAttribute("data-filter");
      document.querySelectorAll("[data-filter]").forEach((p) => p.classList.remove("active"));
      pill.classList.add("active");
      document.querySelectorAll(".feat-card").forEach((card) => {
        const match = cat === "all" || card.getAttribute("data-cat") === cat;
        card.classList.toggle("filtered-out", !match);
      });
    });
  });

  // Clipboard with fallbacks: async API -> execCommand -> select text for Ctrl+C.
  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {}
    try {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.setAttribute("readonly", "");
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand("copy");
      ta.remove();
      return ok;
    } catch {
      return false;
    }
  }

  const copyShaBtn = document.getElementById("copy-sha");
  if (copyShaBtn) {
    copyShaBtn.addEventListener("click", async () => {
      const ok = await copyText(CFG.zipSha256 || "");
      if (!ok) {
        const el = document.querySelector(".js-sha");
        if (el) {
          const range = document.createRange();
          range.selectNodeContents(el);
          const sel = window.getSelection();
          sel.removeAllRanges();
          sel.addRange(range);
        }
      }
      copyShaBtn.textContent = I18N[currentLang][ok ? "common.copied" : "common.selected"];
      setTimeout(() => {
        copyShaBtn.textContent = I18N[currentLang]["common.copy"];
      }, 1800);
    });
  }

  // Init language
  applyLang(currentLang);
})();

(() => {
  const CFG = window.SITE_CONFIG || {};
  const SESSION_KEY = "rustviewer_preview_unlocked_url_v2";
  const VERSION = CFG.version || "v0.1.0";

  // -------------------------------------------------------------------------
  // 1. Bilingual Dictionary (Japanese default / English switch)
  // -------------------------------------------------------------------------
  const I18N = {
    ja: {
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
      "hero.title": '4K の写真も、<br /><span class="serif-it">effortless</span> に一瞬で。',
      "hero.sub":
        "6.6 MB の単体 exe。4K 画像を Windows フォトの約 1/3 のメモリで表示し、待機中の CPU は 0.0%。100% 表示は物理ピクセル等倍、フォルダ内は先読みで待たずに切り替わります。画像の上に UI を一切重ねないネイティブ設計。",
      "hero.dlBtn": "Windows版をダウンロード ({v})",
      "hero.featBtn": "機能を見る →",
      "hero.offline": "テレメトリなし · ワンクリック更新",
      "hero.formatsNote": "* HEIC / HEIF・JPEG XL は Windows の画像拡張機能（Microsoft Store）が入っている場合に表示できます。",
      "kpi.ram": "4K 画像を表示中のメモリ",
      "kpi.idle": "表示中・待機時の CPU",
      "kpi.warm": "起動中ウィンドウで次の画像を表示",
      "kpi.exe": "DLL 不要の単体 exe",
      "bench.title": '軽さは<span class="serif-it">実測</span>で。',
      "bench.desc":
        "同じ 3840×2160 の JPEG を各ビューアで開き、8 秒後のワーキングセットを計測しました。RustViewer は表示に要らない元解像度テクスチャを GPU から外し、縮小表示は Lanczos3 で作った等倍サイズの画像だけを使います。",
      "bench.replay": "もう一度再生 ↻",
      "bench.wpv": "Windows フォト ビューアー",
      "bench.wph": "Windows フォト",
      "bench.method":
        "Windows 11 · Ryzen 5 5600X · RTX 3070 · 1280×800 ウィンドウ · RustViewer は 2 回計測（107 / 115 MB）",
      "bench.note":
        "初回起動は OpenGL ドライバの初期化を含めて約 0.27 秒。2 回目以降は起動中のウィンドウへ Named Pipe でパスを渡すので、普通の画像なら約 25 ms で切り替わります。フォルダ内の前後 3 枚は 180 MB の上限内で先読みします。",
      "shot.alt": "RustViewer の画面（詳細情報サイドバー）",
      "feat.title": '無駄を削いだ、<span class="serif-it">設計精度</span>。',
      "cat.all": "すべて",
      "f1.t": "先読みで待たずに切替",
      "f1.d": "次の 2 枚と前の 1 枚を裏でデコード。上限 180 MB の LRU で管理し、素早く送ったときの古い読み込みは世代カウンタで捨てます。並びはエクスプローラーと同じ自然順。",
      "f2.t": "100% は物理ピクセル等倍",
      "f2.d": "表示位置を物理ピクセルにそろえて 1 画素 = 1 画素で描画。縮小は Lanczos3、拡大はスムーズ／ニアレスト（N）を切替。EXIF の向き 1〜8 と埋め込み ICC の sRGB 変換、透過チェッカーにも対応。",
      "f3.t": "画像の上に UI を重ねない",
      "f3.d": "操作はすべて下のドックへ。ホイールでカーソル位置を中心にズーム、ドラッグで移動、ダブルクリックで全体 ↔ 100%。GIF / WebP / APNG のアニメは再生・一時停止・コマ送り。",
      "f4.t": "画像ごとのメモ",
      "f4.d": "Tab で開く右サイドバーに画像ごとのメモを自動保存。コピー時は 1 行目に画像のフルパスが付きます。同じフォルダの他の画像のメモも一覧でき、日本語 IME の変換中も安全に確定します。",
      "f5.t": "AI プロンプトと撮影情報",
      "f5.d": "PNG の parameters / tEXt / iTXt、EXIF の UserComment に埋め込まれた生成プロンプトや、カメラ・露出・ICC プロファイルを詳細タブに表示してワンクリックでコピー。",
      "f6.t": "シングル起動・関連付け・自動更新",
      "f6.d": "既存のウィンドウで開く（切替可）、「既定のアプリ / プログラムから開く」への登録、ゴミ箱へ移動、画像・パスのコピー。更新は GitHub Releases から SHA-256 を照合してワンクリックで入れ替えます。",
      "inst.title": '<span class="serif-it">3ステップ</span>ですぐに試せます。',
      "inst.s1t": "ZIP をダウンロード＆展開",
      "inst.s1d": "ZIP を任意のフォルダへ展開してください。RustViewer.exe 1 つで動きます（DLL もインストールも不要）。",
      "inst.s2t": "SmartScreen の警告を通過",
      "inst.s2d": "未署名ビルドのため「Windows によって PC が保護されました」と表示された場合は「詳細情報」→「実行」をクリックしてください。",
      "inst.s3t": "ドロップ表示・既定アプリ・自動更新",
      "inst.s3d": "画像をウィンドウへドロップして表示。右下「•••」メニューから既定のアプリへの登録、シングル起動、起動時のアップデート確認をいつでも切り替えられます。",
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
      "sc.anim": "アニメ再生・一時停止 / コマ送り",
      "sc.copy": "画像をコピー",
      "sc.path": "フルパスをコピー",
      "sc.del": "ゴミ箱へ移動して次の画像へ",
      "sc.side": "サイドバー（メモ / 詳細）を開閉",
      "footer.top": "Top ↑",
      "footer.dl": "Download",
    },
    en: {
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
      "hero.title": 'Open 4K photos<br />with <span class="serif-it">effortless</span> speed.',
      "hero.sub":
        "A 6.6 MB single exe. Shows a 4K image with about a third of the memory Windows Photos uses, and sits at 0.0% CPU while idle. 100% is pixel-exact, and the next images in the folder are already decoded. Zero UI drawn over your image.",
      "hero.dlBtn": "Download for Windows ({v})",
      "hero.featBtn": "See features →",
      "hero.offline": "Zero Telemetry · 1-Click Updates",
      "hero.formatsNote": "* HEIC / HEIF and JPEG XL open when the matching Windows image extension (Microsoft Store) is installed.",
      "kpi.ram": "Memory with a 4K image open",
      "kpi.idle": "CPU while showing an image",
      "kpi.warm": "Next image in the running window",
      "kpi.exe": "Single exe, no DLLs",
      "bench.title": 'Lightness, <span class="serif-it">measured</span>.',
      "bench.desc":
        "Each viewer opened the same 3840×2160 JPEG; working set was read 8 seconds later. RustViewer drops the full-resolution GPU texture when it is not needed and draws zoomed-out views from an exact-size Lanczos3 raster.",
      "bench.replay": "Replay bars ↻",
      "bench.wpv": "Windows Photo Viewer",
      "bench.wph": "Windows Photos",
      "bench.method":
        "Windows 11 · Ryzen 5 5600X · RTX 3070 · 1280×800 window · RustViewer measured twice (107 / 115 MB)",
      "bench.note":
        "A cold start takes about 0.27 s, most of it OpenGL driver initialization. After that, a new launch hands the path to the running window over a Named Pipe, so an ordinary image appears in about 25 ms. The previous and next 3 images are prefetched within a 180 MB budget.",
      "shot.alt": "RustViewer window with the details sidebar",
      "feat.title": 'Every pixel, <span class="serif-it">intentional</span>.',
      "cat.all": "All",
      "f1.t": "Prefetch, never wait",
      "f1.d": "The next 2 and previous 1 images decode in the background, held in a 180 MB LRU. Stale requests from fast flipping are dropped by a generation counter. Sorted like Explorer (natural order).",
      "f2.t": "100% means pixel-exact",
      "f2.d": "The image rect is snapped to physical pixels, so one image pixel is one screen pixel. Lanczos3 for downscaling, Smooth / Nearest (N) for upscaling, EXIF orientation 1–8, embedded ICC → sRGB and a transparency checkerboard.",
      "f3.t": "Zero UI over the image",
      "f3.d": "Every control lives in the bottom dock. Wheel zooms around the cursor, drag pans, double-click toggles Fit ↔ 100%. GIF / WebP / APNG animations play, pause and step frame by frame.",
      "f4.t": "A memo for every image",
      "f4.d": "Tab opens a sidebar whose memo is saved per image. Copying puts the image's full path on line 1. Notes from other images in the same folder are one tab away, and Japanese IME composition is handled safely.",
      "f5.t": "AI prompts and camera data",
      "f5.d": "Generation prompts embedded in PNG parameters / tEXt / iTXt or EXIF UserComment, camera and exposure data and the ICC profile show up in the Details tab with one-click copy.",
      "f6.t": "Single instance, Open With, updates",
      "f6.d": "Open in the existing window (toggleable), register for Default Apps / Open With, move to the Recycle Bin, copy image or path. Updates come from GitHub Releases and are SHA-256 verified before a one-click swap.",
      "inst.title": 'Ready in <span class="serif-it">three</span> steps.',
      "inst.s1t": "Download & Extract ZIP",
      "inst.s1d": "Extract the ZIP anywhere. RustViewer.exe runs on its own — no DLLs, no installer.",
      "inst.s2t": "Get Past SmartScreen",
      "inst.s2d": 'Because preview builds are unsigned, click "More info" → "Run anyway" if Windows SmartScreen prompts on first launch.',
      "inst.s3t": "Drop, Register & Stay Updated",
      "inst.s3d": "Drop an image on the window to view it. The bottom-right ••• menu registers RustViewer for Default Apps and toggles single-instance mode and update checks on launch.",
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
      shot.src = `assets/shot_${lang}.webp?v=2`;
      shot.alt = dict["shot.alt"];
    }
    document.querySelectorAll(".js-lang-img").forEach((img) => {
      img.src = `${img.getAttribute("data-base")}_${lang}.webp?v=2`;
    });
  }

  document.querySelectorAll(".js-lang-toggle").forEach((b) => {
    b.addEventListener("click", () => applyLang(currentLang === "ja" ? "en" : "ja"));
  });

  // -------------------------------------------------------------------------
  // 2. Real 4x4 Bayer Ordered Pixel-Dither Wave Engine
  //    (Inspired by uxpilot.ai/labs/pixel-art-ui/pixel-dither-waves)
  // -------------------------------------------------------------------------
  const BAYER4 = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
  ];

  const PALETTES = {
    lime: [
      [9, 9, 11],
      [26, 46, 5],
      [63, 98, 18],
      [101, 163, 13],
      [163, 230, 53],
    ],
    cyan: [
      [11, 13, 16],
      [12, 74, 110],
      [14, 165, 233],
      [52, 211, 153],
      [167, 243, 208],
    ],
    sunset: [
      [11, 13, 16],
      [79, 70, 229],
      [236, 72, 153],
      [52, 211, 153],
      [204, 255, 0],
    ],
  };

  function startHorizonDither(canvas, paletteKeyFn, pixelSize = 5) {
    if (!canvas) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    let w = 0;
    let h = 0;
    let img = null;
    let mouseX = 0.5;

    function resize() {
      const rect = canvas.getBoundingClientRect();
      w = Math.max(40, Math.floor(rect.width / pixelSize));
      h = Math.max(24, Math.floor(rect.height / pixelSize));
      canvas.width = w;
      canvas.height = h;
      img = ctx.createImageData(w, h);
    }
    resize();
    window.addEventListener("resize", resize);
    window.addEventListener(
      "pointermove",
      (e) => {
        mouseX = e.clientX / Math.max(1, window.innerWidth);
      },
      { passive: true }
    );

    let t = 0;
    function frame() {
      if (w > 0 && h > 0 && img) {
        t += 0.022;
        const pal = PALETTES[paletteKeyFn()] || PALETTES.lime;
        const data = img.data;
        const maxIdx = pal.length - 1;
        for (let y = 0; y < h; y++) {
          const ny = y / h; // 0 top -> 1 bottom
          for (let x = 0; x < w; x++) {
            const nx = x / w;
            const wave =
              0.52 +
              0.16 * Math.sin(nx * 6.5 + t + mouseX * 2.2) +
              0.1 * Math.cos(nx * 11.2 - t * 1.45) +
              0.06 * Math.sin((nx + ny) * 9.0 + t * 0.8);
            const raw = Math.max(0, Math.min(1, (ny - (1 - wave)) * 2.15));
            const threshold = (BAYER4[y & 3][x & 3] + 0.5) / 16.0;
            const scaled = raw * maxIdx;
            const baseIdx = Math.floor(scaled);
            const frac = scaled - baseIdx;
            const ci = Math.min(maxIdx, baseIdx + (frac > threshold ? 1 : 0));
            const off = (y * w + x) * 4;
            if (ci === 0) {
              data[off + 3] = 0;
            } else {
              const col = pal[ci];
              data[off] = col[0];
              data[off + 1] = col[1];
              data[off + 2] = col[2];
              data[off + 3] = 240;
            }
          }
        }
        ctx.putImageData(img, 0, 0);
      }
      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
  }

  const activePalette = "lime";

  // Randomized full-screen multi-source Bayer pixel-dither wave field for the password gate
  function startRandomGateDither(canvas, pixelSize = 6) {
    if (!canvas) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    let w = 0;
    let h = 0;
    let img = null;

    function resize() {
      const rect = canvas.getBoundingClientRect();
      w = Math.max(48, Math.floor(rect.width / pixelSize));
      h = Math.max(32, Math.floor(rect.height / pixelSize));
      canvas.width = w;
      canvas.height = h;
      img = ctx.createImageData(w, h);
    }
    resize();
    window.addEventListener("resize", resize);

    // Random drifting wave emitters + random expanding ripple pulses across the whole screen
    const emitters = Array.from({ length: 5 }, () => ({
      x: Math.random(),
      y: Math.random(),
      vx: (Math.random() - 0.5) * 0.0045,
      vy: (Math.random() - 0.5) * 0.0045,
      freq: 10 + Math.random() * 14,
      speed: 0.04 + Math.random() * 0.06,
      phase: Math.random() * Math.PI * 2,
    }));

    const bursts = [];
    function spawnBurst() {
      bursts.push({
        x: 0.08 + Math.random() * 0.84,
        y: 0.08 + Math.random() * 0.84,
        r: 0,
        speed: 0.008 + Math.random() * 0.011,
        width: 0.07 + Math.random() * 0.08,
        life: 1.0,
      });
      if (bursts.length > 5) bursts.shift();
    }
    spawnBurst();
    spawnBurst();

    let t = Math.random() * 100;
    let nextBurstAt = 40;
    let frameCount = 0;

    const overlayEl = document.getElementById("password-gate");
    function frame() {
      // Pause animation once the gate is unlocked to save 100% CPU
      if (overlayEl && overlayEl.classList.contains("hidden")) {
        return;
      }
      if (w > 0 && h > 0 && img) {
        t += 0.025;
        frameCount++;
        if (frameCount >= nextBurstAt) {
          spawnBurst();
          nextBurstAt = frameCount + 45 + Math.floor(Math.random() * 75);
        }

        for (const em of emitters) {
          em.x += em.vx;
          em.y += em.vy;
          if (em.x < 0.05 || em.x > 0.95) em.vx *= -1;
          if (em.y < 0.05 || em.y > 0.95) em.vy *= -1;
          em.phase += em.speed;
        }
        for (let i = bursts.length - 1; i >= 0; i--) {
          bursts[i].r += bursts[i].speed;
          bursts[i].life -= 0.009;
          if (bursts[i].life <= 0) bursts.splice(i, 1);
        }

        const pal = PALETTES.lime;
        const maxIdx = pal.length - 1;
        const data = img.data;
        const aspect = w / Math.max(1, h);

        for (let y = 0; y < h; y++) {
          const ny = y / h;
          const bRow = BAYER4[y & 3];
          for (let x = 0; x < w; x++) {
            const nx = x / w;
            let field = 0;

            // Organic interference from randomly drifting wave sources
            for (let i = 0; i < emitters.length; i++) {
              const em = emitters[i];
              const dx = (nx - em.x) * aspect;
              const dy = ny - em.y;
              const d = Math.sqrt(dx * dx + dy * dy);
              field += Math.sin(d * em.freq - em.phase) * Math.exp(-d * 1.65);
            }

            // Random expanding circular pixel ripples
            let burstBoost = 0;
            for (let i = 0; i < bursts.length; i++) {
              const b = bursts[i];
              const dx = (nx - b.x) * aspect;
              const dy = ny - b.y;
              const d = Math.sqrt(dx * dx + dy * dy);
              const ring = Math.max(0, 1 - Math.abs(d - b.r) / b.width);
              burstBoost += ring * b.life * 0.95;
            }

            const raw = Math.max(0, Math.min(1, field * 0.34 + 0.14 + burstBoost));
            const threshold = (bRow[x & 3] + 0.5) / 16.0;
            const scaled = raw * maxIdx;
            const baseIdx = Math.floor(scaled);
            const ci = Math.min(maxIdx, baseIdx + (scaled - baseIdx > threshold ? 1 : 0));
            const off = (y * w + x) * 4;
            if (ci === 0) {
              data[off + 3] = 0;
            } else {
              const col = pal[ci];
              data[off] = col[0];
              data[off + 1] = col[1];
              data[off + 2] = col[2];
              data[off + 3] = 225;
            }
          }
        }
        ctx.putImageData(img, 0, 0);
      }
      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
  }

  startHorizonDither(document.getElementById("hero-dither-canvas"), () => activePalette, 5);
  startHorizonDither(document.getElementById("footer-dither-canvas"), () => activePalette, 5);
  startRandomGateDither(document.getElementById("gate-dither-canvas"), 6);

  // -------------------------------------------------------------------------
  // 3. Crypto Helpers & Password Gate (SHA-256 + PBKDF2 Encrypted URL)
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
    setTimeout(runBenchmarkRace, 260);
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
  // 4. Benchmark Race Bars & Filter Pills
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
          b.style.transition = "width 1s cubic-bezier(0.22, 1, 0.36, 1)";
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

  // Clipboard with fallbacks: async API -> execCommand -> select the text for Ctrl+C.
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

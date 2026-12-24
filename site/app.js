/**
 * 配布ページの中身。
 *
 * **外部ファイルにしてあります**（2026-09-24）。インラインだと
 * `script-src 'self'` の CSP が効かず、**外から差し込まれる口を閉じられません。**
 * dbboard の `app.js` と同じ形です。
 *
 * **版・落とす先・道具の本数は、どれも手で書きません。**
 * 書くと、変えるたびにページを直す作業が増え、**忘れた分だけ嘘を配ります。**
 */
/**
 * **このファイルの在る所 ＝ 配布ページの根。**日本語の表紙（`/ja/`）は 1 段下から読むので、
 * 写真や `tools.json` を「開いたページから見て ./」で取ると 404 になります。
 */
const SITE_ROOT = new URL('./', document.currentScript?.src ?? location.href);
const fromRoot = (path) => new URL(path, SITE_ROOT).href;
// **訳の中のリンクは表紙から見た形（`./archive.html`）で書いてある。**
// 1 段下の /ja/ で当てると /ja/archive.html（無い）を指していたので、このページから見た形へ直す。
const DEPTH = location.pathname.startsWith(SITE_ROOT.pathname)
  ? location.pathname.slice(SITE_ROOT.pathname.length).split('/').length - 1
  : 0;
const TO_ROOT = DEPTH > 0 ? '../'.repeat(DEPTH) : './';
const fromHere = (fragment) => fragment.replace(/((?:href|src)=")\.\//g, `$1${TO_ROOT}`);

/**
 * **見ている PC に合う 1 枚に「この PC」の印を付ける**（紹介ページの構成 1）。
 * 分からなければ付けない —— 当てずっぽうの印は、違う物を落とさせます。
 */
async function markThisPc() {
  const ua = navigator.userAgent || '';
  let id = null;
  if (/Mac OS X|Macintosh/.test(ua)) id = 'dl-mac';
  if (/Windows/.test(ua)) {
    id = 'dl-win';
    try {
      const hints = await navigator.userAgentData?.getHighEntropyValues?.(['architecture']);
      if (hints && hints.architecture === 'arm') id = 'dl-win-arm';
    } catch {
      // 読めなければ x64 のまま（多い方）。
    }
  }
  // Linux の配布物は x86_64 だけ。ほかの CPU の機械に「この PC」と付けない。
  if (/Linux x86_64/.test(ua) && !/Android/.test(ua)) id = 'dl-linux';
  const card = id && document.getElementById(id)?.closest('.dl');
  if (!card || card.querySelector('.this-pc')) return;
  const mark = document.createElement('span');
  mark.className = 'this-pc';
  mark.setAttribute('data-t', 'dl.this');
  mark.textContent = document.getElementById('this-pc-label')?.textContent || 'This PC';
  card.prepend(mark);
  card.classList.add('mine');
}

// **版・落とす先・道具の一覧は、どれも手で書かない。**
// 書くと、変えるたびにページを直す作業が増え、**忘れた分だけ嘘を配る。**
(async () => {
  const put = (id, text) => {
    const el = document.getElementById(id);
    if (el) el.textContent = text;
  };

  // --- 言語 ---------------------------------------------------------
  // **アプリと同じ 11 言語**（`apps/desktop/src/lib/i18n/locales.ts`）。
  // 英語は HTML に直接書いてあるので、**訳が無い言語でも文章は出ます。**
  const LOCALES = [
    ['en', 'English'], ['ja', '日本語'], ['ko', '한국어'],
    ['zh-CN', '简体中文'], ['zh-TW', '繁體中文'], ['de', 'Deutsch'],
    ['fr', 'Français'], ['es', 'Español'], ['pt-BR', 'Português (Brasil)'],
    ['ru', 'Русский'], ['it', 'Italiano'],
  ];
  const STORED = 'sshboard-site-lang';
  const table = window.SSHBOARD_I18N || {};
  const english = new Map();
  for (const el of document.querySelectorAll('[data-t]')) {
    english.set(el, el.innerHTML);
  }

  const resolve = (tag) => {
    if (!tag) return null;
    const codes = LOCALES.map(([c]) => c);
    if (codes.includes(tag)) return tag;
    const primary = tag.split('-')[0].toLowerCase();
    return (
      codes.find((c) => c.toLowerCase() === primary) ??
      codes.find((c) => c.toLowerCase().startsWith(primary + '-')) ??
      null
    );
  };

  let toolCount = '';
  const shape = document.createElement('template');
  const apply = (code) => {
    const words = code === 'en' ? null : table[code];
    for (const el of document.querySelectorAll('[data-t]')) {
      // **あとから描いたもの（道具の束の見出し）も、最初の英語を控えてから訳す。**
      // 控えが無いと、英語へ戻したときに `undefined` が出ていました。
      if (!english.has(el)) english.set(el, el.innerHTML);
      const key = el.getAttribute('data-t');
      const said = words && words[key];
      const next = said ? fromHere(said) : english.get(el);
      // **もう出ている文と同じなら作り直さない。**作り直すと、中身が同じでも
      // ブラウザは「いちばん大きな文が描けた時刻」を後ろへずらす（モバイルで LCP 5.6 秒だった）。
      // 書き方の違い（実体参照・属性の引用符）で食い違わないよう、同じ形へ直してから比べる。
      shape.innerHTML = next;
      if (shape.innerHTML !== el.innerHTML) el.innerHTML = next;
    }
    // **訳を当てると中の span も作り直される。**数はここで入れ直す ——
    // 訳へ数を焼き込むと、道具が増えた日に**その言語だけ嘘になる。**
    put('tool-count', toolCount);
    // **写真も言語に合わせる。**
    //
    // 撮ってあるのは日本語と英語の 2 組だけです。
    // **他の 8 言語には英語の画面を出します** —— 日本語の画面より、
    // まだ読める人が多いためで、**「撮っていない」を隠すためではありません。**
    // （`Not yet` に、残りの言語の写真が無いことを書いてあります。）
    const shots = code === 'ja' ? 'ja' : 'en';
    // **もう同じ絵なら入れ直さない。**同じ住所でも読み直しになり、表紙の大きな 1 枚が
    // 「いちばん大きな絵が出た時刻」を後ろへずらしていた。
    const show = (img, url) => {
      if (img && img.src !== url) img.src = url;
    };
    for (const view of ['connections', 'files', 'console', 'band', 'diag']) {
      show(document.getElementById(`shot-${view}`), fromRoot(`shots/${shots}/${view}.webp`));
    }
    // 表紙の大きな 1 枚（端末の画面）も合わせる。
    show(document.getElementById('shot-hero'), fromRoot(`shots/${shots}/console.webp`));
    document.documentElement.lang = code;
    try {
      localStorage.setItem(STORED, code);
    } catch {
      /* 記憶できないだけ。**画面は出す。** */
    }
  };

  const picker = document.getElementById('lang');
  if (picker) {
    for (const [code, native] of LOCALES) {
      const option = document.createElement('option');
      option.value = code;
      option.textContent = native;
      picker.append(option);
    }
    let stored = null;
    try {
      stored = localStorage.getItem(STORED);
    } catch {
      /* 読めないだけ */
    }
    // **言語ごとの住所を持つページ（`/ja/` など）は、その言語で開く。**検索はそこを
    // その言語のページとして載せるので、前に選んだ言語へ戻すと、載っている中身と違う物が出ます。
    const pageLang = resolve(document.documentElement.dataset.pageLang);
    const start = pageLang ?? resolve(stored) ?? resolve(navigator.language) ?? 'en';
    picker.value = start;
    apply(start);
    picker.addEventListener('change', () => apply(picker.value));
  }

  // --- 道具の一覧 ---------------------------------------------------
  // `tools/make-site-tools.py` が `#[tool(` から作ったもの。
  // **道具を足して直し忘れる、が起きない形。**
  try {
    const res = await fetch(fromRoot('tools.json'));
    if (!res.ok) throw new Error(String(res.status));
    const data = await res.json();
    toolCount = String(data.total);
    put('tool-count', toolCount);
    const host = document.getElementById('tools');
    if (host) {
      const englishGroup = (key) => window.SSHBOARD_GROUPS?.[key] ?? key;
      const lang = picker ? picker.value : 'en';
      const heading = (key) => (lang !== 'en' && table[lang]?.[`tools.${key}`]) || englishGroup(key);
      host.innerHTML = data.groups
        .map(
          (g) =>
            `<h3 data-t="tools.${g.key}">${heading(g.key)}</h3>` +
            '<table class="tools"><tbody>' +
            g.tools
              .map((t) => `<tr><td><code>${t.name}</code></td><td>${t.line}</td></tr>`)
              .join('') +
            '</tbody></table>'
        )
        .join('');
      // **束の見出しは英語を控えに置き、最初から今の言語で描く。**描いたあとに当て直すと、
      // 出ている文をまとめて作り直していた（数の入った説明の段も）。
      for (const h of host.querySelectorAll('h3[data-t]')) {
        english.set(h, englishGroup(h.getAttribute('data-t').slice('tools.'.length)));
      }
    }
  } catch {
    const host = document.getElementById('tools');
    if (host) {
      host.innerHTML =
        '<p class="note">The tool list could not be loaded. ' +
        '<a href="https://github.com/meta-taro/sshboard">See the source</a>.</p>';
    }
  }

  // --- 版と落とす先 -------------------------------------------------
  try {
    // **`updater` は版ではなく更新の宛先**なので、数える対象から外す（D51）。
    const res = await fetch(
      'https://api.github.com/repos/meta-taro/sshboard/releases?per_page=10'
    );
    if (!res.ok) throw new Error(String(res.status));
    const list = await res.json();
    const rel = (Array.isArray(list) ? list : []).find(
      (x) => !x.draft && x.tag_name !== 'updater'
    );
    if (!rel) throw new Error('no release');

    put('ver', rel.tag_name);
    const d = new Date(rel.published_at);
    const ymd = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(
      d.getDate()
    ).padStart(2, '0')}`;
    put('when', `${rel.tag_name} · ${ymd}`);

    // **どの資産がどの OS・CPU 向けかは `releases.js` が 1 か所で決める**（過去の版のページと共有）。
    const sorted = window.SSHBOARD_RELEASES.sortAssets(rel.assets);
    const wire = (linkId, sizeId, asset) => {
      if (!asset) return;
      const a = document.getElementById(linkId);
      if (a) a.href = asset.browser_download_url;
      put(sizeId, `${asset.name} · ${(asset.size / 1048576).toFixed(1)} MB`);
    };
    wire('dl-mac', 'size-mac', sorted.mac);
    wire('dl-win', 'size-win', sorted.winX64);
    wire('dl-win-arm', 'size-win-arm', sorted.winArm);
    wire('dl-msi', 'size-msi', sorted.msiX64);
    wire('dl-msi-arm', 'size-msi-arm', sorted.msiArm);
    wire('dl-linux', 'size-linux', sorted.linuxAppImage);
    wire('dl-linux-deb', 'size-linux-deb', sorted.linuxDeb);
    // **Linux の札と入れ方は、配布物が在る版でだけ出す。**無い版で出すと、押した先に何も無い。
    if (sorted.linuxAppImage) {
      for (const el of document.querySelectorAll('[data-needs="linux"]')) el.hidden = false;
    }
    markThisPc();
  } catch {
    // **黙って古い物を配らない。**読めなかったことを出す
    put('ver', 'see Releases');
    put('when', 'Could not read the release list — check the Releases page.');
  }
})();

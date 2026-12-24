/*
 * 配布ページのアクセス解析（Google アナリティクス 4・2026-12-24）。
 *
 * 何人が来て、どこから来たかを数え、ページの題や説明を直すために使います。
 * 使っていることは、どのページも下の帯（class="analytics-note"）に書いてあります。
 *
 * - **本番の住所でだけ動きます。**手元や試験で開いたときは何も送りません
 *   （試験の訪問が数に混ざらないように）
 * - 設定をこのファイルに置くのは、CSP で**ページの中に書いたスクリプトを通さない**ためです
 * - アプリ（sshboard 本体）には解析を入れていません。これは配布ページだけのものです
 */
(function () {
  var MEASUREMENT_ID = 'G-NQTG8SG4W4';
  var PRODUCTION_HOST = 'meta-taro.github.io';

  if (location.hostname !== PRODUCTION_HOST) return;

  window.dataLayer = window.dataLayer || [];
  function gtag() {
    window.dataLayer.push(arguments);
  }
  window.gtag = gtag;
  gtag('js', new Date());
  gtag('config', MEASUREMENT_ID);

  var tag = document.createElement('script');
  tag.async = true;
  tag.src = 'https://www.googletagmanager.com/gtag/js?id=' + MEASUREMENT_ID;
  document.head.appendChild(tag);
})();

/**
 * RustViewer Homepage Configuration
 *
 * 【今後サイトを一般公開する手順 / How to go public later】
 * 1. 下の `passwordGateEnabled` を `false` に変更
 * 2. `publicDownloadUrl` に配布ZIPのURLを設定
 * 3. index.html の `<meta name="robots" content="noindex, nofollow" />` を削除
 */
window.SITE_CONFIG = {
  // true = テスト配布用パスワード保護 ON / false = 一般公開モード
  passwordGateEnabled: true,

  // Release metadata
  version: "v0.1.1",
  zipFilename: "RustViewer-v0.1.1-win-x64.zip",
  zipSizeLabel: "2.9 MB",
  zipSha256: "4f032cee5dbedbb3297f612a52325301ed4b654b15797fc2ee16211ee5289a96",

  // 一般公開モード (passwordGateEnabled: false) のときに使われるダウンロードURL
  publicDownloadUrl: "",

  // パスワード保護用パラメータ（平文パスワードや直リンクは含まれません）
  gateSaltHex: "748eae7f4f6eec6bf8e34ff4aea68cb1",
  gateHashHex: "b498ea5b3caad72bbcd19c029a4e5fe185bef640ec2540d3469828af7819ce91",
  encryptedDownloadUrlB64:
    "17so7ugIr8Ttq1gFZED/clCK5ssF88vgSNgNnie4UMCC723gLYy5reYF7/wGHctHAr+ZMw05LFP+3JzTxzlX+GCdAuJi48htLJ4zgNbLQTG7UI2KVkez8xh6pQ==",
};

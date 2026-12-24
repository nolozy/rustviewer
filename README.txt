RustViewer v1.1.0  (Windows 10 / 11 x64)
==========================================

[日本語]
- RustViewer.exe 1 つで動くポータブル版です。インストールや DLL は不要です。
- 初回は SmartScreen に「Windows によって PC が保護されました」と出ることがあります。
  「詳細情報」→「実行」で起動できます（電子署名を付けていないため）。
- 画像をウィンドウへドロップするか、画像ファイルを RustViewer.exe にドロップして開きます。
- 右下の「•••」メニュー:
    既定のアプリ / プログラムから開くに登録、既存のウィンドウで開く、起動時のアップデート確認、
    日本語 / EN 切替、ホイール動作（ズーム / 前後切替）、拡大補間（スムーズ / ニアレスト）
- 主な操作:
    ← / →  前 / 次の画像      F / 1  全体表示 / 100%      R / Shift+R  回転
    Tab    メモ・詳細サイドバー  Ctrl+C  画像をコピー       Ctrl+Shift+C  フルパスをコピー
    I      カラーピッカー      V  2枚比較（分割 / 並列）    Shift+V  比較元に固定
    Delete ゴミ箱へ移動        ?  ショートカット一覧
- カメラ RAW（CR2 / CR3 / NEF / ARW / DNG / RAF / ORF / RW2）は、ファイルに埋め込まれたプレビュー画像を表示します。
- HEIC / HEIF・JPEG XL は Windows の画像拡張機能（Microsoft Store）が入っている場合に表示できます。
- 設定とメモは %LOCALAPPDATA%\rustviewer\RustViewer\data\workspace.json に保存されます。
  ファイルが壊れていた場合は、元の内容を同じ場所の workspace.broken-*.json に残します。
- 関連付けを外す: RustViewer.exe --unregister
- 不具合や要望は、「•••」メニューの「フィードバックを送る」から送れます。
- MIT ライセンスのオープンソースです。同梱の LICENSE.txt と THIRD-PARTY-NOTICES.txt をご覧ください。

[English]
- Portable build: RustViewer.exe runs on its own, no installer and no DLLs.
- On first launch SmartScreen may say "Windows protected your PC" because the exe is
  not code-signed. Click "More info" -> "Run anyway".
- Drop an image on the window (or on RustViewer.exe) to open it.
- The bottom-right "•••" menu registers Open With / Default Apps, toggles the single-instance window
  and update checks on launch, and switches language, mouse-wheel mode and upscale filter.
- Keys: Left / Right prev / next, F / 1 fit / 100%, R / Shift+R rotate, Tab sidebar,
  I color picker, V compare two images, Shift+V pin the reference,
  Ctrl+C copy image, Ctrl+Shift+C copy full path, Delete move to Recycle Bin, ? all shortcuts.
- Camera RAW (CR2 / CR3 / NEF / ARW / DNG / RAF / ORF / RW2) shows the preview embedded in the file.
- HEIC / HEIF and JPEG XL open when the matching Windows image extension is installed.
- Settings and notes: %LOCALAPPDATA%\rustviewer\RustViewer\data\workspace.json
  If that file is ever damaged, the original is kept next to it as workspace.broken-*.json.
- Remove file associations: RustViewer.exe --unregister
- Found a bug or have an idea? Use "Send feedback" in the "•••" menu.
- Open source under the MIT License. See LICENSE.txt and THIRD-PARTY-NOTICES.txt.

Site     : https://rustviewer.nolozy.com/
Feedback : https://rustviewer.nolozy.com/feedback
Source   : https://github.com/nolozy/rustviewer

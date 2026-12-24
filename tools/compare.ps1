param([string]$File, [int]$Settle = 8)
# Opens $File in Windows Photos and in the legacy Windows Photo Viewer, records memory of the
# processes that appeared, then closes only those processes.
function Snap() { Get-Process | Select-Object Id, ProcessName }
function Measure-New($before, $nameRegex) {
  $new = Get-Process | Where-Object { $_.ProcessName -match $nameRegex -and -not ($before.Id -contains $_.Id) }
  $ws = ($new | Measure-Object WorkingSet64 -Sum).Sum / 1MB
  $pv = ($new | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB
  [pscustomobject]@{ procs = ($new | ForEach-Object { "$($_.ProcessName)#$($_.Id)" }) -join ","; ws = [math]::Round($ws,1); private = [math]::Round($pv,1); ids = $new.Id }
}

# Windows Photos (packaged app)
$b = Snap
Start-Process "ms-photos:viewer?fileName=$([uri]::EscapeDataString($File))"
Start-Sleep -Seconds $Settle
$r = Measure-New $b "^(Photos|Microsoft\.Photos)$"
"Photos: $($r.procs) ws=$($r.ws)MB private=$($r.private)MB"
$c0 = 0; foreach ($id in $r.ids) { $c0 += (Get-Process -Id $id).TotalProcessorTime.TotalMilliseconds }
Start-Sleep -Seconds 5
$c1 = 0; foreach ($id in $r.ids) { $c1 += (Get-Process -Id $id).TotalProcessorTime.TotalMilliseconds }
"Photos idle cpu ms over 5s: $([math]::Round($c1-$c0,1))"
foreach ($id in $r.ids) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }

# Legacy Windows Photo Viewer
$b = Snap
$p = Start-Process rundll32.exe -ArgumentList "`"C:\Program Files\Windows Photo Viewer\PhotoViewer.dll`", ImageView_Fullscreen $File" -PassThru
Start-Sleep -Seconds $Settle
$p.Refresh()
"PhotoViewer: ws=$([math]::Round($p.WorkingSet64/1MB,1))MB private=$([math]::Round($p.PrivateMemorySize64/1MB,1))MB"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue

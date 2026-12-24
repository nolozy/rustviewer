param([string]$Exe, [string]$File = "", [int]$Settle = 3, [int]$Idle = 10)
# Launch, wait $Settle s, read memory, then measure CPU time consumed over $Idle s of idling.
Remove-Item Env:RUSTVIEWER_TRACE -ErrorAction SilentlyContinue
Remove-Item Env:RUSTVIEWER_TRACE_EXIT -ErrorAction SilentlyContinue
$a = @("--new-window")
if ($File) { $a += "`"$File`"" }
$p = Start-Process $Exe -ArgumentList $a -PassThru
Start-Sleep -Seconds $Settle
$p.Refresh()
$ws = [math]::Round($p.WorkingSet64 / 1MB, 1)
$pv = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
$c0 = $p.TotalProcessorTime.TotalMilliseconds
Start-Sleep -Seconds $Idle
$p.Refresh()
$c1 = $p.TotalProcessorTime.TotalMilliseconds
$cpuPct = [math]::Round(($c1 - $c0) / ($Idle * 1000 * [Environment]::ProcessorCount) * 100, 3)
$p.Refresh()
$ws2 = [math]::Round($p.WorkingSet64 / 1MB, 1)
Stop-Process -Id $p.Id -Force
"file=$([IO.Path]::GetFileName($File)) ws_after_${Settle}s=${ws}MB private=${pv}MB ws_end=${ws2}MB idle_cpu_ms=$([math]::Round($c1-$c0,1)) idle_cpu_pct=$cpuPct"

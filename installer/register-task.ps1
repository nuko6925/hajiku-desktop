# Hajiku キーボードをログオン時に「最上位の特権」で起動するタスクを登録する (インストーラーから呼ぶ)
# 管理者権限で動くゲーム (Easy Anti-Cheat の回避で管理者として起動した VRChat など) にも文字を送れるように
param([string]$Exe, [string]$User)
$ErrorActionPreference = 'Stop'
$a = New-ScheduledTaskAction -Execute $Exe -Argument '--hidden --no-task'
$t = New-ScheduledTaskTrigger -AtLogOn -User $User
$p = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Highest
# 電源につないでいなくても動かす・時間で止めない・二重に起動しない
$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -Priority 4
Register-ScheduledTask -TaskPath '\Hajiku\' -TaskName 'Keyboard' -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null

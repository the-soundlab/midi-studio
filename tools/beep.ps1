# Signalmelodien rund um hörbare Tests.
#   .\beep.ps1 start   -> aufsteigend: in etwa 30 Sekunden beginnt ein hörbarer Test
#   .\beep.ps1 ende    -> absteigend mit Schlusston: Test fertig, wieder Ruhe
param([ValidateSet('start', 'ende')] [string]$Art = 'start')

# Frequenz in Hz und Dauer in Millisekunden; 0 Hz = Pause
$melodien = @{
    start = @(@(523, 110), @(659, 110), @(784, 110), @(0, 60), @(784, 110), @(1047, 320))
    ende  = @(@(1047, 110), @(784, 110), @(659, 110), @(0, 60), @(523, 110), @(784, 140), @(523, 320))
}
foreach ($ton in $melodien[$Art]) {
    if ($ton[0] -eq 0) { Start-Sleep -Milliseconds $ton[1] } else { [Console]::Beep($ton[0], $ton[1]) }
}

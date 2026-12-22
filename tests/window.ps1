# Uses the window like a person would: start and stop with the hotkeys, a mark
# with a typed label. Then looks for the report. Leaves screenshots in -Shots.
param([Parameter(Mandatory)][string]$Exe, [string]$Shots = 'screenshots')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace Win -Name Api -MemberDefinition @'
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr window, System.Text.StringBuilder text, int max);
'@
New-Item $Shots -ItemType Directory -Force | Out-Null

function Press([byte[]]$Keys) {
    foreach ($k in $Keys) { [Win.Api]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }
    [array]::Reverse($Keys)
    foreach ($k in $Keys) { [Win.Api]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }
}
function Shot($Name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = [Drawing.Bitmap]::new($b.Width, $b.Height)
    [Drawing.Graphics]::FromImage($image).CopyFromScreen(0, 0, 0, 0, $b.Size)
    $image.Save((Join-Path (Resolve-Path $Shots) "$Name.png"))
    $title = [Text.StringBuilder]::new(200)
    [void][Win.Api]::GetWindowText([Win.Api]::GetForegroundWindow(), $title, 200)
    "$Name`: in front is '$title'"
}
$ctrl, $shift, $enter, $f9, $f10, $v = 0x11, 0x10, 0x0D, 0x78, 0x79, 0x56
$label = 'зайшов у голос'
$folder = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'plux-bench'
$before = @(Get-ChildItem $folder -Filter *.html -ErrorAction Ignore).Count

$app = Start-Process $Exe -ArgumentList '--lang', 'uk', 'window', 'explorer' -PassThru
Start-Sleep 4
Shot '1-window'
Press $ctrl, $shift, $f9
Start-Sleep 5
Shot '2-recording'
Press $ctrl, $shift, $f10
Start-Sleep 1
Set-Clipboard $label
Press $ctrl, $v
Start-Sleep 1
Shot '3-prompt'
Press $enter
Start-Sleep 3
Shot '4-marked'
Press $ctrl, $shift, $f9
Start-Sleep 6
Shot '5-report'

$reports = @(Get-ChildItem $folder -Filter *.html | Sort-Object LastWriteTime)
if ($reports.Count -ne $before + 1) { throw "expected one new report, found $($reports.Count - $before)" }
$html = Get-Content $reports[-1] -Raw -Encoding utf8
if (-not $html.Contains("`"label`":`"$label`"")) { throw 'the mark is not in the report' }
$app.Refresh()
if ($app.HasExited) { throw "the window is gone, exit code $($app.ExitCode)" }

# Closing the window in the middle of a recording must save it as well.
Press $ctrl, $shift, $f9
Start-Sleep 4
if (-not $app.CloseMainWindow()) { throw 'there is no window to close' }
if (-not $app.WaitForExit(10000)) { throw 'the window does not close' }
$count = @(Get-ChildItem $folder -Filter *.html).Count
if ($count -ne $before + 2) { throw 'closing the window has lost the recording' }
"OK: $count reports in the folder, exit code $($app.ExitCode)"

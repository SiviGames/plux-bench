# Uses the window like a person would: start and stop with the hotkeys, a mark
# with a typed label while another program fills the screen. Then looks for the
# report. Leaves screenshots in -Shots.
#
# Some CI machines show the first-run pages of Windows over everything. Nothing
# is typed or clicked there, and they keep Ctrl+Shift+F10 for themselves. So the
# button is used for the mark, the label goes straight to the prompt, and the
# pictures are taken of the windows themselves.
param([Parameter(Mandatory)][string]$Exe, [string]$Shots = 'screenshots')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace Win -Name Api -MemberDefinition @'
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr window, System.Text.StringBuilder text, int max);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr w, string l);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, int[] rect);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, UIntPtr extra);
'@
New-Item $Shots -ItemType Directory -Force | Out-Null

function Press([byte[]]$Keys) {
    foreach ($k in $Keys) { [Win.Api]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }
    [array]::Reverse($Keys)
    foreach ($k in $Keys) { [Win.Api]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }
}
function Front {
    $title = [Text.StringBuilder]::new(200)
    [void][Win.Api]::GetWindowText([Win.Api]::GetForegroundWindow(), $title, 200)
    "$title"
}
function Find-Prompt { [Win.Api]::FindWindowEx(0, 0, 'plux-bench-prompt', [NullString]::Value) }
function Shot($Name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = [Drawing.Bitmap]::new($b.Width, $b.Height)
    $canvas = [Drawing.Graphics]::FromImage($image)
    if ($covered) {
        $app.Refresh()
        foreach ($window in $app.MainWindowHandle, (Find-Prompt)) {
            $r = [int[]]::new(4)
            if ($window -eq 0 -or -not [Win.Api]::GetWindowRect($window, $r)) { continue }
            $one = [Drawing.Bitmap]::new([Math]::Max(1, $r[2] - $r[0]), [Math]::Max(1, $r[3] - $r[1]))
            $g = [Drawing.Graphics]::FromImage($one)
            $dc = $g.GetHdc()
            [void][Win.Api]::PrintWindow($window, $dc, 2)
            $g.ReleaseHdc($dc)
            $canvas.DrawImage($one, $r[0], $r[1])
        }
    } else {
        $canvas.CopyFromScreen(0, 0, 0, 0, $b.Size)
    }
    $image.Save((Join-Path (Resolve-Path $Shots) "$Name.png"))
    "$Name`: in front is '$(Front)'"
}
$ctrl, $shift, $enter, $f9, $f10, $v = 0x11, 0x10, 0x0D, 0x78, 0x79, 0x56
$label = 'зайшов у голос'
$folder = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'plux-bench'
$before = @(Get-ChildItem $folder -Filter *.html -ErrorAction Ignore).Count

$app = Start-Process $Exe -ArgumentList '--lang', 'uk', 'window', 'explorer' -PassThru
Start-Sleep 4
$covered = (Front) -eq 'Microsoft account'
if ($covered) { 'The first-run pages of Windows cover the screen: the keyboard focus is not tested here.' }
elseif ((Front) -ne 'plux-bench') { throw "the window is behind '$(Front)'" }
Shot '1-window'
Press $ctrl, $shift, $f9
Start-Sleep 5
Shot '2-recording'
if (-not $covered) {
    # Another program that takes the whole screen once it is clicked.
    $code = 'Add-Type -AssemblyName System.Windows.Forms; $f = [Windows.Forms.Form]::new();' +
        '$f.Text = "other program"; $f.FormBorderStyle = "None"; $f.BackColor = "DarkSlateGray";' +
        '$f.StartPosition = "Manual"; $f.SetBounds(800, 100, 200, 400); $f.TopMost = $true;' +
        '$f.Add_Click({ $f.TopMost = $false; $f.WindowState = "Maximized" }); [void]$f.ShowDialog()'
    $code = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    $other = Start-Process pwsh -ArgumentList '-NoProfile', '-EncodedCommand', $code -WindowStyle Hidden -PassThru
    Start-Sleep 5
    [void][Win.Api]::SetCursorPos(900, 300)
    [Win.Api]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Win.Api]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep 1
    if ((Front) -ne 'other program') { throw "the other program is not in front, but '$(Front)'" }
}
if ($covered) {
    $app.Refresh()
    $button = [Win.Api]::FindWindowEx($app.MainWindowHandle, 0, 'BUTTON', 'Поставити мітку')
    [void][Win.Api]::PostMessage($button, 0x00F5, 0, 0) # BM_CLICK
} else {
    Press $ctrl, $shift, $f10
}
Start-Sleep 1
if ((Find-Prompt) -eq 0) { throw 'the prompt has not opened' }
if ($covered) {
    $edit = [Win.Api]::FindWindowEx((Find-Prompt), 0, 'EDIT', [NullString]::Value)
    [void][Win.Api]::SendMessage($edit, 0x000C, 0, $label) # WM_SETTEXT
} else {
    if ([Win.Api]::GetForegroundWindow() -ne (Find-Prompt)) { throw "the prompt is behind '$(Front)'" }
    Set-Clipboard $label
    Press $ctrl, $v
}
Start-Sleep 1
Shot '3-prompt'
if ($covered) {
    [void][Win.Api]::PostMessage((Find-Prompt), 0x0111, 1, 0) # WM_COMMAND, IDOK
} else {
    Press $enter
}
Start-Sleep 3
if ((Find-Prompt) -ne 0) { throw 'the prompt is still open' }
if (-not $covered) {
    if ((Front) -ne 'other program') { throw "the keyboard went to '$(Front)' after the mark" }
    $other.Kill()
    Start-Sleep 1
}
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

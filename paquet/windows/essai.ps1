# Essai de bout en bout, pour une machine jetable : installe Vigie, lance de vrais
# serveurs, les regarde, les arrête, puis désinstalle.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Set-Location (Join-Path $PSScriptRoot '..\..')
if (-not $env:CI) { throw 'Cet essai installe et désinstalle Vigie : il est réservé aux machines de GitHub.' }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace Win -Name Api -ReferencedAssemblies Accessibility -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("oleacc.dll")] static extern int AccessibleObjectFromWindow(IntPtr h, int id, ref Guid iid, out Accessibility.IAccessible found);
[DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, int[] r);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p, IntPtr a, string c, string t);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, System.Text.StringBuilder l);
[DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendText(IntPtr h, uint m, IntPtr w, string l);
public class Button { public IntPtr Handle; public string Name; public int Top, Left; }
// Rôle et nom annoncés par un lecteur d'écran ; 43 est le rôle « bouton ».
public static string Spoken(IntPtr h) {
    var iid = new Guid("618736E0-3C3D-11CF-810C-00AA00389B71");
    Accessibility.IAccessible found;
    if (AccessibleObjectFromWindow(h, -4, ref iid, out found) != 0) return "";
    return found.get_accRole(0) + " " + found.get_accName(0);
}
public static System.Collections.Generic.List<Button> Buttons(IntPtr window) {
    var found = new System.Collections.Generic.List<Button>();
    for (var h = FindWindowExW(window, IntPtr.Zero, "Button", null); h != IntPtr.Zero; h = FindWindowExW(window, h, "Button", null)) {
        var text = new System.Text.StringBuilder(200);
        SendMessageW(h, 0x0D, (IntPtr)200, text);
        var r = new int[4];
        GetWindowRect(h, r);
        if (IsWindowVisible(h)) found.Add(new Button { Handle = h, Name = text.ToString(), Top = r[1], Left = r[0] });
    }
    return found;
}
'@
$captures = New-Item -ItemType Directory -Force dist\captures
$failures = 0

function Check($name, $ok) {
    Write-Host $(if ($ok) { "ok      $name" } else { "ECHEC   $name" })
    if (-not $ok) { $script:failures++ }
}
function Wait-For($seconds, $condition) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if (& $condition) { return $true }
        Start-Sleep -Milliseconds 200
    }
    return $false
}
function Capture($name) {
    $b = [Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size)
    $image.Save("$captures\$name.png")
}
function Listening($port) { [bool](Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction Ignore) }
function Window { [Win.Api]::FindWindowW('VigieWindow', [NullString]::Value) }
function Buttons($name) {
    @([Win.Api]::Buttons((Window)) | Where-Object { $_.Name -eq $name } | Sort-Object Top)
}
function Click($button) { [void][Win.Api]::PostMessageW($button.Handle, 0xF5, 0, 0) }
function List { (& $exe --list | Out-String).Trim() }
function Open-Menu {
    $point = [IntPtr]((150 -shl 16) -bor 760)
    [void][Win.Api]::PostMessageW((Window), 0x8001, $point, [IntPtr]0x7B)
    Start-Sleep -Milliseconds 900
}

# Trois projets, lancés comme on le fait d'habitude.
$work = New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\projets"
$shop = New-Item -ItemType Directory -Force "$work\boutique"
Set-Content "$shop\package.json" '{"scripts":{"dev":"node server.js"}}'
Set-Content "$shop\server.js" 'require("http").createServer((q, r) => r.end("ok")).listen(3100)'
git -C $shop init -q -b essai
$docs = New-Item -ItemType Directory -Force "$work\docs & notes"
Set-Content "$docs\pyproject.toml" ''
$api = New-Item -ItemType Directory -Force "$work\api"
Set-Content "$api\package.json" '{}'
Set-Content "$api\keep.js" 'const {fork} = require("child_process"); const go = () => fork("./web.js").on("exit", go); go()'
Set-Content "$api\web.js" 'require("http").createServer((q, r) => r.end("ok")).listen(3200, "127.0.0.1")'
Start-Process cmd '/c npm run dev' -WorkingDirectory $shop -WindowStyle Hidden
# Dans une console visible, pour essayer « Afficher ».
Start-Process conhost 'cmd /c python -m http.server 8123' -WorkingDirectory $docs
Start-Process node 'keep.js' -WorkingDirectory $api -WindowStyle Hidden
Check 'les serveurs d''essai démarrent' (Wait-For 60 { (Listening 3100) -and (Listening 3200) -and (Listening 8123) })

Start-Process dist\Vigie-Setup.exe '/VERYSILENT /SUPPRESSMSGBOXES /LOG=dist\captures\installation.log' -Wait
$exe = "$env:LOCALAPPDATA\Programs\Vigie\vigie.exe"
Check 'installée pour l''utilisateur' (Test-Path $exe)
Check 'raccourci du menu Démarrer' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Vigie.lnk")

$list = List
Write-Host $list
Check 'npm run dev reconnu, avec sa branche' ($list -match 'boutique\s+localhost:3100\s+Node\.js · essai')
Check 'python -m http.server reconnu' ($list -match 'docs & notes\s+localhost:8123\s+Python HTTP')
Check 'serveur relancé par un script reconnu' ($list -match 'api\s+localhost:3200\s+Node\.js')
Check 'mémoire affichée' ($list -match 'boutique.* · [1-9]\d* MB · ')
Check 'rien d''autre n''est listé' ($list -match '(?m)^3 servers running')

$time = Measure-Command { List | Out-Null }
Write-Host "Un scan complet, démarrage compris : $([int]$time.TotalMilliseconds) ms"

Start-Process $exe
Check 'la fenêtre s''ouvre' (Wait-For 15 { (Window) -ne 0 -and [Win.Api]::IsWindowVisible((Window)) })
[void][Win.Api]::SetWindowPos((Window), [IntPtr]-1, 20, 20, 0, 0, 0x1)
Start-Sleep 2
Capture '1-fenetre'
$process = Get-Process vigie
Check 'douze boutons' ([Win.Api]::Buttons((Window)).Count -eq 12)
$spoken = @([Win.Api]::Buttons((Window)) | ForEach-Object { [Win.Api]::Spoken($_.Handle) })
Write-Host "Annoncés : $($spoken -join ', ')"
Check 'boutons nommés pour un lecteur d''écran' (@($spoken -match '^43 (Copy|Stop|localhost:\d+|Add .+ to favorites)').Count -eq 12)

Start-Process $exe
Start-Sleep 1
Check 'une seule Vigie à la fois' (@(Get-Process vigie).Count -eq 1)

Open-Menu
Capture '2-menu'
[Windows.Forms.SendKeys]::SendWait('{ESC}')
Start-Sleep -Milliseconds 300

# Clic droit sur la ligne d'un serveur.
function Open-RowMenu($label) {
    $point = [IntPtr](((Buttons $label)[0].Top -shl 16) -bor 200)
    [void][Win.Api]::PostMessageW((Window), 0x7B, (Window), $point)
    Start-Sleep -Milliseconds 900
}
function Close-Menu {
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 300
}
Open-RowMenu 'localhost:8123'
Capture '2b-menu-ligne'
[Windows.Forms.SendKeys]::SendWait('s{ENTER}') # Show, puis Stop
$console = (Get-Process cmd, conhost -ErrorAction Ignore | Where-Object MainWindowHandle -ne 0).MainWindowHandle
Check 'afficher la console du serveur' (Wait-For 5 { [Win.Api]::GetForegroundWindow() -in $console })

# Les boutons suivent l'ordre de la liste.
function Stop-Row($name) {
    $names = (List) -split '\r?\n' | ForEach-Object { ($_ -split '\s{2,}')[0] }
    $index = [array]::IndexOf(@($names), $name)
    Click (Buttons 'Stop')[$index]
}
function Npm { Get-CimInstance Win32_Process -Filter "Name='node.exe'" | Where-Object CommandLine -match 'npm-cli' }

Stop-Row 'boutique'
Check 'arrêter npm run dev' (Wait-For 10 { -not (Listening 3100) })
Check 'npm est arrêté aussi' (Wait-For 5 { -not (Npm) })
Check 'les autres restent' ((Listening 3200) -and (Listening 8123))
Start-Sleep 1

Open-Menu
Capture '2c-menu-relancer'
[Windows.Forms.SendKeys]::SendWait('r')
Check 'relancer npm run dev' (Wait-For 30 { Listening 3100 })
Start-Sleep 4
Capture '2d-relance'
Open-RowMenu 'localhost:3100'
Capture '2e-menu-relance'
Close-Menu
Check 'relancé avec la même commande' ([bool](Npm))
Check 'de nouveau dans la liste' ((List) -match 'boutique\s+localhost:3100')

Stop-Row 'api'
Check 'arrêter le serveur relancé par un script' (Wait-For 10 { -not (Listening 3200) })
Start-Sleep 2
Check 'il ne revient pas' (-not (Listening 3200))
Stop-Row 'boutique'
Check 'arrêter le serveur relancé par Vigie' (Wait-For 10 { -not (Listening 3100) })
Check 'python reste' (Listening 8123)
Start-Sleep 1

Click (Buttons 'Copy')[0]
Check 'copier l''adresse' (Wait-For 5 { (Get-Clipboard) -eq 'http://localhost:8123' })

# Favoris : l'étoile, puis lancer et arrêter depuis la ligne, qui reste en haut.
$favorites = "$env:APPDATA\Vigie\favorites.json"
Start-Process cmd '/c npm run dev' -WorkingDirectory $shop -WindowStyle Hidden
Check 'npm run dev de nouveau dans la fenêtre' (Wait-For 40 { Buttons 'Add boutique to favorites' })
Click (Buttons 'Add boutique to favorites')[0]
Check 'mettre en favori' (Wait-For 5 { Buttons 'Remove boutique from favorites' })
Check 'le favori passe en premier' ((Buttons 'localhost:3100')[0].Top -lt (Buttons 'localhost:8123')[0].Top)
Check 'favori enregistré' ((Get-Content $favorites -Raw) -match '"npm"')
Start-Sleep 1
Capture '4-favori'
Click (Buttons 'Stop')[0]
Check 'arrêter un favori' (Wait-For 10 { -not (Listening 3100) -and (Buttons 'Start') })
Start-Sleep 1
Capture '5-favori-arrete'
Click (Buttons 'Start')[0]
Check 'lancer un favori' (Wait-For 30 { Listening 3100 })
Check 'lancé par npm' ([bool](Npm))
Check 'reconnu une fois lancé' (Wait-For 10 { (Buttons 'localhost:3100') -and -not (Buttons 'Start') })
Click (Buttons 'Stop')[0]
Check 'arrêter le favori relancé' (Wait-For 10 { -not (Listening 3100) -and (Buttons 'Start') })

# Un projet jamais lancé, ajouté par son dossier.
$page = New-Item -ItemType Directory -Force "$work\vitrine"
Set-Content "$page\index.html" '<h1>vitrine</h1>'
Open-Menu
[Windows.Forms.SendKeys]::SendWait('a')
$null = Wait-For 10 { [Win.Api]::FindWindowW('#32770', [NullString]::Value) -ne 0 }
Start-Sleep 2
Capture '6-dossier'
$dialog = [Win.Api]::FindWindowW('#32770', [NullString]::Value)
$edit = [Win.Api]::FindWindowExW($dialog, [IntPtr]::Zero, 'Edit', [NullString]::Value)
[void][Win.Api]::SendText($edit, 0x0C, [IntPtr]::Zero, "$page")
Start-Sleep 1
$ok = [Win.Api]::FindWindowExW($dialog, [IntPtr]::Zero, 'Button', 'OK')
[void][Win.Api]::PostMessageW($ok, 0xF5, 0, 0)
Check 'ajouter un projet' (Wait-For 10 { Buttons 'Remove vitrine from favorites' })
Start-Sleep 1
Capture '7-projet-ajoute'
Click (Buttons 'Start')[1]
Check 'lancer le projet ajouté' (Wait-For 30 { Listening 8000 })
Check 'il répond' ((Invoke-WebRequest http://127.0.0.1:8000 -UseBasicParsing).Content -match 'vitrine')
Check 'reconnu dans sa ligne' (Wait-For 10 { Buttons 'localhost:8000' })
Click (Buttons 'Stop')[0]
Check 'arrêter le projet ajouté' (Wait-For 10 { -not (Listening 8000) -and @(Buttons 'Start').Count -eq 2 })

$process | Stop-Process -Force
Start-Sleep 1
Start-Process $exe
Check 'favoris gardés après un redémarrage' (Wait-For 15 { @(Buttons 'Start').Count -eq 2 })
$process = Get-Process vigie
[void][Win.Api]::SetWindowPos((Window), [IntPtr]-1, 20, 20, 0, 0, 0x1)
foreach ($name in 'boutique', 'vitrine') {
    Click (Buttons "Remove $name from favorites")[0]
    Start-Sleep 1
}
Check 'retirer des favoris' (-not (Buttons 'Start') -and (Get-Content $favorites -Raw).Trim() -eq '[]')

# Un favori qui lance deux serveurs : une ligne chacun, à lancer et arrêter seul.
$duo = New-Item -ItemType Directory -Force "$work\duo"
git -C $duo init -q -b essai
Set-Content "$duo\package.json" '{"scripts":{"dev":"node dev.js"}}'
Set-Content "$duo\dev.js" 'for (const d of ["api", "web"]) require("child_process").spawn("npm run dev", {cwd: d, shell: true, stdio: "inherit"})'
foreach ($part in @('api', 3301), @('web', 3302)) {
    $dir = New-Item -ItemType Directory -Force "$duo\$($part[0])"
    Set-Content "$dir\package.json" '{"scripts":{"dev":"node server.js"}}'
    Set-Content "$dir\server.js" "require('http').createServer((q, r) => r.end('ok')).listen($($part[1]))"
}
$process | Stop-Process -Force
Start-Sleep 1
$favorite = @{ project = 'duo'; kind = ''; dir = "$duo"; command = @('npm', 'run', 'dev') }
Set-Content $favorites "[$($favorite | ConvertTo-Json)]"
Start-Process $exe
Check 'favori à deux serveurs' (Wait-For 15 { Buttons 'Start' })
$process = Get-Process vigie
[void][Win.Api]::SetWindowPos((Window), [IntPtr]-1, 20, 20, 0, 0, 0x1)
Click (Buttons 'Start')[0]
Check 'lancer les deux' (Wait-For 40 { (Buttons 'localhost:3301') -and (Buttons 'localhost:3302') })
Check 'chacun a sa ligne enregistrée' (Wait-For 10 { (Get-Content $favorites -Raw) -match '"parts"' })
Start-Sleep 3
$api, $web = (Buttons 'localhost:3301')[0].Top, (Buttons 'localhost:3302')[0].Top
Click (Buttons 'Stop' | Where-Object Top -eq $api)[0]
Check 'arrêter un seul des deux' (Wait-For 10 { -not (Listening 3301) -and (Buttons 'Start') })
Check 'l''autre tourne encore' (Listening 3302)
Capture '8-un-sur-deux'
Click (Buttons 'Start')[0]
Check 'relancer celui-là seul' (Wait-For 40 { Buttons 'localhost:3301' })
foreach ($port in 3301, 3302) {
    $top = (Buttons "localhost:$port")[0].Top
    Click (Buttons 'Stop' | Where-Object Top -eq $top)[0]
    Check "arrêter le port $port" (Wait-For 10 { -not (Listening $port) -and -not (Buttons "localhost:$port") })
}
Check 'tout lancer, ou un par un' (Wait-For 10 { (Buttons 'Start all') -and @(Buttons 'Start').Count -eq 2 })
Capture '9-un-par-un'
Click (Buttons 'Remove duo from favorites')[0]
Start-Sleep 1
# Les terminaux ouverts par ces lancements ont gardé le clavier. Vigie relancée d'ici
# peut le reprendre, comme après un vrai clic sur son icône.
$process | Stop-Process -Force
Start-Sleep 1
Start-Process $exe
Check 'Vigie relancée' (Wait-For 15 { (Window) -ne 0 -and [Win.Api]::IsWindowVisible((Window)) })
$process = Get-Process vigie
[void][Win.Api]::SetWindowPos((Window), [IntPtr]-1, 20, 20, 0, 0, 0x1)

Get-Process python | Stop-Process -Force
Start-Sleep 3
Capture '3-vide'

$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
Open-Menu
[Windows.Forms.SendKeys]::SendWait('o')
Start-Sleep 1
$value = (Get-ItemProperty $run -ErrorAction Ignore).Vigie
Check 'ouverture au démarrage activée' ($value -eq "`"$exe`" --hidden")

# Fermer la fenêtre laisse l'icône ; la charge doit alors être minuscule.
[void][Win.Api]::PostMessageW((Window), 0x10, 0, 0)
Start-Sleep 1
Check 'fermer masque la fenêtre sans quitter' (-not [Win.Api]::IsWindowVisible((Window)) -and -not $process.HasExited)
$process.Refresh(); $before = $process.TotalProcessorTime
Start-Sleep 20
$process.Refresh(); $used = ($process.TotalProcessorTime - $before).TotalMilliseconds
Write-Host "Fenêtre fermée : $([math]::Round($used / 200, 2)) % d'un cœur, $([int]($process.PrivateMemorySize64 / 1MB)) Mo"

Start-Process "$env:LOCALAPPDATA\Programs\Vigie\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES' -Wait
Check 'désinstallation complète' (Wait-For 15 { -not (Test-Path $exe) -and -not (Get-Process vigie -ErrorAction Ignore) })
Check 'ouverture au démarrage retirée' (-not (Get-ItemProperty $run -ErrorAction Ignore).Vigie)

if ($failures) { throw "$failures vérification(s) en échec" }

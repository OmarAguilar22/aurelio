# Instalador de Aurelio para Windows: compila la terminal y deja listo el banner y el prompt de PowerShell.
#   Fastfetch   -> info del sistema + logo al abrir cada pestaña
#   Oh My Posh  -> prompt con iconos (usuario | ruta | rama git | hora)
#   CaskaydiaCove Nerd Font -> los iconos del prompt
#   PSReadLine  -> resaltado y sugerencias del historial (ya viene con PowerShell)
# Uso:  powershell -ExecutionPolicy Bypass -File .\install.ps1 [-Force]
#   -Force: reemplaza un perfil que ya cargue fastfetch/oh-my-posh/starship (deja copia .bak)
#   Siempre agrega el aviso de carpeta (OSC 7) para que Aurelio restaure la carpeta de cada pestaña.
param([switch]$Force)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Install-Tool($cmd, $id) {
    if (Get-Command $cmd -ErrorAction SilentlyContinue) { Write-Host "  $cmd ya está instalado"; return }
    Write-Host "  instalando $id..."
    winget install --id $id -e --silent --accept-source-agreements --accept-package-agreements
    if ($LASTEXITCODE -ne 0) { throw "winget no pudo instalar $id" }
}

Write-Host '1/4 Herramientas'
Install-Tool fastfetch Fastfetch-cli.Fastfetch
Install-Tool oh-my-posh JanDeDobbeleer.OhMyPosh
# winget no refresca el PATH de esta sesión
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')

Write-Host '2/4 Fuente CaskaydiaCove Nerd Font'
oh-my-posh font install CascadiaCode --user

Write-Host '3/4 Aurelio'
# Config en ~/.config/aurelio (igual en Windows, Mac y Linux). Nunca sobrescribe la tuya ni tus temas.
$confDir = Join-Path $env:USERPROFILE '.config\aurelio'
New-Item -ItemType Directory -Force (Join-Path $confDir 'themes') | Out-Null
Get-ChildItem themes -Filter *.conf | Where-Object { -not (Test-Path (Join-Path $confDir "themes\$($_.Name)")) } |
    Copy-Item -Destination (Join-Path $confDir 'themes')
if (-not (Test-Path (Join-Path $confDir 'aurelio.conf'))) {
    if (Test-Path aurelio.conf) {
        Copy-Item aurelio.conf (Join-Path $confDir 'aurelio.conf')   # versión anterior: la config vivía en el repo
        Write-Host "  aurelio.conf copiado a $confDir (Aurelio ya no lee el de la carpeta actual)"
    } else {
        Copy-Item aurelio.conf.example (Join-Path $confDir 'aurelio.conf')
    }
}
if (Get-Command cargo -ErrorAction SilentlyContinue) {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo build falló' }
} else {
    Write-Warning 'Falta Rust (https://rustup.rs): instálalo y corre "cargo build --release"'
}

Write-Host '4/4 Perfil de PowerShell'
$begin = '# >>> aurelio >>>'
$end = '# <<< aurelio <<<'
$tools = @'
# Las pestañas de Aurelio que abren una conexión (BD/SSH/API) no muestran el banner.
if (-not $env:AURELIO_STARTUP_CMD -and (Get-Command fastfetch -ErrorAction SilentlyContinue)) { fastfetch }

# El init de oh-my-posh se guarda en caché: generarlo en cada arranque cuesta cientos de ms.
# shortcut: la caché no se invalida sola; tras actualizar oh-my-posh o cambiar de tema, borra el archivo.
$ompCache = Join-Path $env:LOCALAPPDATA 'aurelio\omp-init.ps1'
if (-not (Test-Path $ompCache) -and (Get-Command oh-my-posh -ErrorAction SilentlyContinue)) {
    New-Item -ItemType Directory -Force (Split-Path $ompCache) | Out-Null
    (oh-my-posh init pwsh --config paradox --print) -replace '^\$env:POSH_SESSION_ID = .*', '$env:POSH_SESSION_ID = [guid]::NewGuid().ToString()' |
        Set-Content $ompCache -Encoding UTF8
}
if (Test-Path $ompCache) { . $ompCache }

# Sugerencias del historial (PSReadLine 2.1+; Windows PowerShell 5.1 trae 2.0 y lo ignora)
try { Set-PSReadLineOption -PredictionSource History -ErrorAction Stop } catch {}

'@
$osc7 = @'
# Avisa a Aurelio la carpeta actual (OSC 7) en cada prompt: al reabrir, cada pestaña vuelve a su carpeta.
# Envuelve el prompt existente (oh-my-posh, starship o el normal) llamándolo primero, para no perder su $?.
if (-not $global:__aurelioHooked) {
    $global:__aurelioHooked = $true
    $global:__aurelioPrompt = $function:prompt
    function global:prompt {
        & $global:__aurelioPrompt
        $p = $executionContext.SessionState.Path.CurrentLocation
        if ($p.Provider.Name -eq 'FileSystem') {
            [Console]::Write("$([char]27)]7;file://$env:COMPUTERNAME/$($p.ProviderPath -replace '\\', '/')$([char]27)\")
        }
    }
}
'@

$docs = [Environment]::GetFolderPath('MyDocuments')
foreach ($profilePath in "$docs\WindowsPowerShell\Microsoft.PowerShell_profile.ps1", "$docs\PowerShell\Microsoft.PowerShell_profile.ps1") {
    $current = if (Test-Path $profilePath) { Get-Content $profilePath -Raw } else { '' }
    if ($null -eq $current) { $current = '' }
    $outside = [regex]::Replace($current, "(?s)$([regex]::Escape($begin)).*?$([regex]::Escape($end))\r?\n?", '')
    $withTools = $true
    if ($outside -match 'fastfetch|oh-my-posh|starship') {
        if ($Force) {
            Copy-Item $profilePath "$profilePath.bak" -Force
            $outside = ($outside -split "\r?\n" | Where-Object { $_ -notmatch 'fastfetch|oh-my-posh|starship' }) -join "`r`n"
            Write-Host "  copia en $profilePath.bak"
        } else {
            $withTools = $false
            Write-Warning "$profilePath ya carga fastfetch/oh-my-posh/starship: se respeta y solo se agrega el aviso de carpeta. -Force para reemplazarlo."
        }
    }
    # al final: el aviso de carpeta debe envolver el prompt que definan las líneas de arriba
    $block = "$begin`r`n# Generado por install.ps1 de Aurelio.`r`n" + $(if ($withTools) { $tools } else { '' }) + $osc7 + "`r`n$end"
    New-Item -ItemType Directory -Force (Split-Path $profilePath) | Out-Null
    Set-Content $profilePath (($outside.Trim() + "`r`n`r`n" + $block).TrimStart()) -Encoding UTF8
    Write-Host "  $profilePath listo"
}
Remove-Item (Join-Path $env:LOCALAPPDATA 'aurelio\omp-init.ps1') -ErrorAction SilentlyContinue

Write-Host "`nListo. Ejecutable: $PSScriptRoot\target\release\aurelio.exe"

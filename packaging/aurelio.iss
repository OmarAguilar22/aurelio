; Instalador de Windows (Inno Setup 6). Desde la raíz del repo:
;   cargo build --release
;   & "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" packaging\aurelio.iss
; Sale en target\instalador\Aurelio-setup-<versión>.exe
; shortcut: la versión se repite aquí y en Cargo.toml; si se automatiza en CI, pasarla con /DAppVersion=

; /DExeDir=otra\carpeta si Aurelio está abierto y bloquea target\release\aurelio.exe
#ifndef ExeDir
  #define ExeDir "target\release"
#endif
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{E68A3034-E330-4312-88EB-9D2F10F0B6B4}
AppName=Aurelio
AppVersion={#AppVersion}
AppPublisher=Aurelio
DefaultDirName={autopf}\Aurelio
DefaultGroupName=Aurelio
DisableProgramGroupPage=yes
; Sin admin: se instala para tu usuario (AppData\Local\Programs\Aurelio)
PrivilegesRequired=lowest
SourceDir=..
OutputDir=target\instalador
OutputBaseFilename=Aurelio-setup-{#AppVersion}
SetupIconFile=aurelio.ico
UninstallDisplayIcon={app}\aurelio.exe
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "escritorio"; Description: "Crear acceso en el escritorio"; Flags: unchecked
Name: "micro"; Description: "Instalar micro con winget (editor de las notas, Alt+O)"

[Files]
Source: "{#ExeDir}\aurelio.exe"; DestDir: "{app}"; Flags: ignoreversion
; Aurelio los copia a %USERPROFILE%\.config\aurelio la primera vez que abre (si no tienes config)
Source: "aurelio.conf.example"; DestDir: "{app}"; Flags: ignoreversion
Source: "themes\*.conf"; DestDir: "{app}\themes"; Flags: ignoreversion

[Icons]
Name: "{group}\Aurelio"; Filename: "{app}\aurelio.exe"
Name: "{autodesktop}\Aurelio"; Filename: "{app}\aurelio.exe"; Tasks: escritorio

[Run]
Filename: "winget"; Parameters: "install -e --id zyedidia.micro --silent --accept-source-agreements --accept-package-agreements"; StatusMsg: "Instalando micro..."; Flags: runhidden waituntilterminated skipifdoesntexist; Tasks: micro
Filename: "{app}\aurelio.exe"; Description: "Abrir Aurelio"; Flags: nowait postinstall skipifsilent

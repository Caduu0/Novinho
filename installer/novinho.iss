; Instalador do Novinho (Inno Setup 6). Instala por usuário, sem pedir administrador.
; Compilar: iscc /DAppVersion=0.2.0 /DSourceExe=..\target\release\novinho.exe installer\novinho.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\target\release\novinho.exe"
#endif

[Setup]
AppId={{6F1E3A52-8C4B-4D7A-9B21-5A0E7C9D4F13}
AppName=Novinho
AppVersion={#AppVersion}
AppPublisher=Novinho
DefaultDirName={localappdata}\Programs\Novinho
DefaultGroupName=Novinho
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=Novinho-Setup
SetupIconFile=..\assets\logo.ico
; a logo no lugar da caixinha padrão do Inno (vários tamanhos: ele escolhe pela escala da tela)
WizardSmallImageFile=canto-55.bmp,canto-83.bmp,canto-110.bmp,canto-138.bmp
WizardImageFile=lateral-164.bmp,lateral-328.bmp
; na lista de programas do Windows, só o nome: a versão já tem coluna própria
UninstallDisplayName=Novinho
UninstallDisplayIcon={app}\novinho-2.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "Criar um atalho na área de trabalho"; GroupDescription: "Atalhos:"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "Novinho.exe"; Flags: ignoreversion
; ícone dos atalhos: o nome muda junto com a marca (ver SHORTCUT_ICON em crates/client-ui/src/win.rs)
Source: "..\assets\logo.ico"; DestDir: "{app}"; DestName: "novinho-2.ico"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Novinho"; Filename: "{app}\Novinho.exe"; IconFilename: "{app}\novinho-2.ico"
Name: "{autodesktop}\Novinho"; Filename: "{app}\Novinho.exe"; IconFilename: "{app}\novinho-2.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\Novinho.exe"; Description: "Abrir o Novinho"; Flags: nowait postinstall skipifsilent

[Registry]
; "Abrir junto com o Windows" (ligado dentro do app): a desinstalação apaga a marcação
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Novinho"; Flags: dontcreatekey uninsdeletevalue

[UninstallDelete]
; sobras da atualização automática
Type: files; Name: "{app}\Novinho.old.exe"
Type: files; Name: "{app}\Novinho.new.exe"
Type: files; Name: "{app}\Novinho.new.part"

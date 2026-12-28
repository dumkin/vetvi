[Setup]
AppId={code:ApplicationId}
AppName=Vetvi
AppPublisher=Danil Dumkin
AppPublisherURL=https://github.com/dumkin/vetvi
AppVersion={#Version}
VersionInfoVersion={#NumericVersion}
VersionInfoProductTextVersion={#Version}
SetupIconFile=vetvi.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Vetvi
DisableProgramGroupPage=yes
CreateUninstallRegKey=not IsolatedTest
UsePreviousAppDir=not IsolatedTest
UsePreviousLanguage=no
UninstallDisplayIcon={app}\vetvi.exe
Compression=lzma2
SolidCompression=yes
OutputDir={#Destination}
OutputBaseFilename={#FileName}
WizardStyle=modern

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\Vetvi"; Filename: "{app}\vetvi.exe"; WorkingDir: "{app}"; AppUserModelID: "io.github.dumkin.vetvi"; Check: not IsolatedTest

[Code]
function IsolatedTest: Boolean;
begin
  Result := ExpandConstant('{param:VETVIQA|0}') = '1';
end;

function ApplicationId(Param: String): String;
begin
  if IsolatedTest then
    Result := 'Vetvi-Isolated-Test'
  else
    Result := 'Vetvi';
end;

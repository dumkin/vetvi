[Setup]
AppId={code:ApplicationId}
AppName=Gitik
AppPublisher=Danil Dumkin
AppPublisherURL=https://github.com/dumkin/gitik
AppVersion={#Version}
VersionInfoVersion={#NumericVersion}
VersionInfoProductTextVersion={#Version}
SetupIconFile=gitik.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Gitik
DisableProgramGroupPage=yes
CreateUninstallRegKey=not IsolatedTest
UsePreviousAppDir=not IsolatedTest
UsePreviousLanguage=no
UninstallDisplayIcon={app}\gitik.exe
Compression=lzma2
SolidCompression=yes
OutputDir={#Destination}
OutputBaseFilename={#FileName}
WizardStyle=modern

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\Gitik"; Filename: "{app}\gitik.exe"; WorkingDir: "{app}"; Check: not IsolatedTest

[Code]
function IsolatedTest: Boolean;
begin
  Result := ExpandConstant('{param:GITIKQA|0}') = '1';
end;

function ApplicationId(Param: String): String;
begin
  if IsolatedTest then
    Result := 'Gitik-Isolated-Test'
  else
    Result := 'Gitik';
end;

$ErrorActionPreference = 'Stop'

param(
    [Parameter(Mandatory = $true)]
    [string]$Executable
)

function Read-U16([byte[]]$Bytes, [int]$Offset) {
    [BitConverter]::ToUInt16($Bytes, $Offset)
}
function Read-U32([byte[]]$Bytes, [int]$Offset) {
    [BitConverter]::ToUInt32($Bytes, $Offset)
}
function Convert-RvaToOffset([uint32]$Rva, $Sections) {
    foreach ($section in $Sections) {
        $span = [Math]::Max([uint64]$section.VirtualSize, [uint64]$section.RawSize)
        $start = [uint64]$section.VirtualAddress
        if ([uint64]$Rva -ge $start -and [uint64]$Rva -lt ($start + $span)) {
            $delta = [uint64]$Rva - $start
            if ($delta -ge [uint64]$section.RawSize) {
                throw ('RVA 0x{0:X8} points beyond raw section data.' -f $Rva)
            }
            return [int]([uint64]$section.RawPointer + $delta)
        }
    }
    throw ('Could not map PE RVA 0x{0:X8} to a file offset.' -f $Rva)
}

$path = (Resolve-Path -LiteralPath $Executable).Path
[byte[]]$bytes = [IO.File]::ReadAllBytes($path)
if ($bytes.Length -lt 256 -or (Read-U16 $bytes 0) -ne 0x5A4D) {
    throw 'Portable executable does not have a valid DOS/PE header.'
}
$pe = [int](Read-U32 $bytes 0x3C)
if ($pe -lt 0 -or $pe + 24 -gt $bytes.Length -or (Read-U32 $bytes $pe) -ne 0x00004550) {
    throw 'Portable executable has an invalid PE signature/header.'
}
$sectionCount = Read-U16 $bytes ($pe + 6)
$optionalSize = Read-U16 $bytes ($pe + 20)
$optional = $pe + 24
$magic = Read-U16 $bytes $optional
if ($magic -eq 0x20B) { $directoryBase = $optional + 112 }
elseif ($magic -eq 0x10B) { $directoryBase = $optional + 96 }
else { throw ('Unsupported PE optional-header magic: 0x{0:X4}' -f $magic) }
if ($optionalSize -lt ($directoryBase - $optional + 24)) {
    throw 'PE optional header does not contain the resource data-directory entry.'
}
$resourceRva = Read-U32 $bytes ($directoryBase + 16)
$resourceSize = Read-U32 $bytes ($directoryBase + 20)
if ($resourceRva -eq 0 -or $resourceSize -lt 16) {
    throw 'PE resource data-directory is missing or empty.'
}
$sectionTable = $optional + $optionalSize
$sections = @()
for ($i = 0; $i -lt $sectionCount; $i++) {
    $s = $sectionTable + ($i * 40)
    if ($s + 40 -gt $bytes.Length) { throw 'PE section table is truncated.' }
    $name = [Text.Encoding]::ASCII.GetString($bytes, $s, 8).Trim([char]0)
    $sections += [pscustomobject]@{
        Name = $name
        VirtualSize = (Read-U32 $bytes ($s + 8))
        VirtualAddress = (Read-U32 $bytes ($s + 12))
        RawSize = (Read-U32 $bytes ($s + 16))
        RawPointer = (Read-U32 $bytes ($s + 20))
    }
}
if (-not ($sections | Where-Object { $_.Name -eq '.rsrc' })) {
    throw 'Portable executable has no .rsrc section.'
}
$root = Convert-RvaToOffset $resourceRva $sections
if ($root + 16 -gt $bytes.Length) { throw 'PE resource directory root is truncated.' }
$named = Read-U16 $bytes ($root + 12)
$ids = Read-U16 $bytes ($root + 14)
$entryCount = [int]$named + [int]$ids
if ($entryCount -lt 1 -or $root + 16 + ($entryCount * 8) -gt $bytes.Length) {
    throw 'PE resource directory root entries are missing or truncated.'
}
$types = @()
for ($i = 0; $i -lt $entryCount; $i++) {
    $entry = $root + 16 + ($i * 8)
    $nameField = Read-U32 $bytes $entry
    if (($nameField -band 0x80000000) -eq 0) {
        $types += [int]($nameField -band 0xFFFF)
    }
}
if ($types -notcontains 14 -or $types -notcontains 3) {
    throw ('PE resource type IDs found at root: {0}. Required RT_GROUP_ICON=14 and RT_ICON=3.' -f (($types | Sort-Object -Unique) -join ', '))
}
$info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
if ($info.ProductName -ne 'MyExplorer' -or $info.FileDescription -ne 'MyExplorer') {
    throw 'Portable executable version metadata is not branded MyExplorer.'
}
Write-Host ('Verified PE resources: .rsrc present; RT_GROUP_ICON=14 and RT_ICON=3; ProductName={0}; FileDescription={1}' -f $info.ProductName, $info.FileDescription)

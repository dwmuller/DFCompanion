[CmdletBinding()]
param(
    [Parameter(Position = 0, Mandatory = $true)]
    [string]$Function,

    [Parameter(Position = 1, ValueFromRemainingArguments = $true)]
    [string[]]$Arguments = @(),

    [string]$Module = "rpc.dfcompanion",

    [string]$HostName = "127.0.0.1",

    [int]$Port = $(if ($env:DFHACK_PORT) { [int]$env:DFHACK_PORT } else { 5000 })
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

# --- Minimal Protobuf Wire Helpers ---
function Write-Varint {
    param([System.IO.Stream]$Stream, [uint64]$Value)
    while ($true) {
        [byte]$b = $Value -band 0x7F
        $Value = $Value -shr 7
        if ($Value -ne 0) {
            $Stream.WriteByte($b -bor 0x80)
        } else {
            $Stream.WriteByte($b)
            break
        }
    }
}

function Read-Varint {
    param([byte[]]$Data, [ref]$Offset)
    [uint64]$result = 0
    [int]$shift = 0
    while ($true) {
        if ($Offset.Value -ge $Data.Length) {
            throw "Unexpected end of protobuf data while reading varint"
        }
        [byte]$b = $Data[$Offset.Value]
        $Offset.Value++
        $result = $result -bor (([uint64]($b -band 0x7F)) -shl $shift)
        if (($b -band 0x80) -eq 0) {
            return $result
        }
        $shift += 7
    }
}

function Write-FieldString {
    param([System.IO.Stream]$Stream, [int]$FieldNum, [string]$Text)
    [byte[]]$raw = [System.Text.Encoding]::UTF8.GetBytes($Text)
    [uint64]$tag = ([uint64]$FieldNum -shl 3) -bor 2  # wire type 2 = length-delimited
    Write-Varint -Stream $Stream -Value $tag
    Write-Varint -Stream $Stream -Value ([uint64]$raw.Length)
    if ($raw.Length -gt 0) {
        $Stream.Write($raw, 0, $raw.Length)
    }
}

function Read-Fields {
    param([byte[]]$Data)
    $fields = @{}
    [int]$offset = 0
    while ($offset -lt $Data.Length) {
        [uint64]$tag = Read-Varint -Data $Data -Offset ([ref]$offset)
        [int]$fieldNum = [int]($tag -shr 3)
        [int]$wireType = [int]($tag -band 0x07)

        if (-not $fields.ContainsKey($fieldNum)) {
            $fields[$fieldNum] = [System.Collections.Generic.List[object]]::new()
        }

        if ($wireType -eq 0) {
            [uint64]$val = Read-Varint -Data $Data -Offset ([ref]$offset)
            $fields[$fieldNum].Add($val)
        } elseif ($wireType -eq 2) {
            [int]$len = [int](Read-Varint -Data $Data -Offset ([ref]$offset))
            [byte[]]$slice = [byte[]]::new($len)
            if ($len -gt 0) {
                [Array]::Copy($Data, $offset, $slice, 0, $len)
                $offset += $len
            }
            $fields[$fieldNum].Add($slice)
        } else {
            throw "Unsupported protobuf wire type: $wireType"
        }
    }
    return $fields
}

# --- DFHack RPC Framing ---
function Read-Exact {
    param([System.IO.Stream]$Stream, [int]$Count)
    [byte[]]$buf = [byte[]]::new($Count)
    [int]$total = 0
    while ($total -lt $Count) {
        [int]$read = $Stream.Read($buf, $total, $Count - $total)
        if ($read -le 0) {
            throw "Socket closed by DFHack"
        }
        $total += $read
    }
    return $buf
}

function Send-DFHackRpc {
    param(
        [System.IO.BinaryWriter]$Writer,
        [System.IO.Stream]$Stream,
        [int16]$MsgId,
        [byte[]]$Payload
    )

    # Header: int16 msg_id, 2 bytes padding, int32 payload_size (little-endian)
    $Writer.Write($MsgId)
    $Writer.Write([int16]0)
    $Writer.Write([int32]$Payload.Length)
    if ($Payload.Length -gt 0) {
        $Writer.Write($Payload)
    }
    $Writer.Flush()

    while ($true) {
        [byte[]]$hdr = Read-Exact -Stream $Stream -Count 8
        [int16]$respId = [BitConverter]::ToInt16($hdr, 0)
        [int32]$respSize = [BitConverter]::ToInt32($hdr, 4)

        if ($respId -eq -2) {  # RPC_REPLY_FAIL: respSize is command_result error code
            throw "RPC call failed (command_result: $respSize)"
        }

        [byte[]]$body = if ($respSize -gt 0) { Read-Exact -Stream $Stream -Count $respSize } else { [byte[]]::new(0) }

        if ($respId -eq -1) {  # RPC_REPLY_RESULT
            return $body
        } elseif ($respId -eq -3) {  # RPC_MESSAGE_TEXT
            $textFields = Read-Fields -Data $body
            if ($textFields.ContainsKey(1)) {
                foreach ($fragment in $textFields[1]) {
                    $msg = [System.Text.Encoding]::UTF8.GetString($fragment)
                    Write-Host -NoNewline "[DFHack] $msg"
                }
            }
        }
    }
}

$client = [System.Net.Sockets.TcpClient]::new()
$client.ReceiveTimeout = 5000
$client.SendTimeout = 5000

try {
    $client.Connect($HostName, $Port)
    $stream = $client.GetStream()
    $writer = [System.IO.BinaryWriter]::new($stream, [System.Text.Encoding]::UTF8, $true)

    # 1. Handshake: "DFHack?\n" + int32 version 1
    $writer.Write([System.Text.Encoding]::ASCII.GetBytes("DFHack?`n"))
    $writer.Write([int32]1)
    $writer.Flush()

    [byte[]]$respHdr = Read-Exact -Stream $stream -Count 12
    [string]$magic = [System.Text.Encoding]::ASCII.GetString($respHdr, 0, 8)
    if ($magic -ne "DFHack!`n") {
        throw "Invalid handshake response: $magic"
    }

    # 2. BindMethod (ID 0) for RunLua
    $bindStream = [System.IO.MemoryStream]::new()
    Write-FieldString -Stream $bindStream -FieldNum 1 -Text "RunLua"
    Write-FieldString -Stream $bindStream -FieldNum 2 -Text "dfproto.CoreRunLuaRequest"
    Write-FieldString -Stream $bindStream -FieldNum 3 -Text "dfproto.StringListMessage"
    $bindResp = Read-Fields -Data (Send-DFHackRpc -Writer $writer -Stream $stream -MsgId 0 -Payload $bindStream.ToArray())
    [int16]$runLuaId = [int16]$bindResp[1][0]

    # 3. Call RunLua
    $luaStream = [System.IO.MemoryStream]::new()
    Write-FieldString -Stream $luaStream -FieldNum 1 -Text $Module
    Write-FieldString -Stream $luaStream -FieldNum 2 -Text $Function
    foreach ($arg in $Arguments) {
        Write-FieldString -Stream $luaStream -FieldNum 3 -Text $arg
    }

    $luaResp = Read-Fields -Data (Send-DFHackRpc -Writer $writer -Stream $stream -MsgId $runLuaId -Payload $luaStream.ToArray())

    if (-not $luaResp.ContainsKey(1) -or $luaResp[1].Count -eq 0) {
        Write-Output "(no return values)"
    } else {
        for ($i = 0; $i -lt $luaResp[1].Count; $i++) {
            $val = [System.Text.Encoding]::UTF8.GetString($luaResp[1][$i])
            Write-Output "[$i] $val"
        }
    }
}
finally {
    $client.Dispose()
}

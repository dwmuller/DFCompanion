import socket
import struct

HOST = "127.0.0.1"
PORT = 5000

# --- Minimal Protobuf Wire Helpers ---
def encode_varint(value: int) -> bytes:
    buf = bytearray()
    while True:
        to_write = value & 0x7F
        value >>= 7
        if value:
            buf.append(to_write | 0x80)
        else:
            buf.append(to_write)
            break
    return bytes(buf)

def decode_varint(data: bytes, offset: int = 0):
    result = 0
    shift = 0
    while True:
        b = data[offset]
        offset += 1
        result |= (b & 0x7F) << shift
        if not (b & 0x80):
            return result, offset
        shift += 7

def encode_field_string(field_num: int, text: str) -> bytes:
    raw = text.encode("utf-8")
    tag = (field_num << 3) | 2  # wire type 2 = length-delimited
    return encode_varint(tag) + encode_varint(len(raw)) + raw

def decode_fields(data: bytes):
    """Decodes top-level varint (wire 0) and string/bytes (wire 2) fields."""
    offset = 0
    fields = {}
    while offset < len(data):
        tag, offset = decode_varint(data, offset)
        field_num = tag >> 3
        wire_type = tag & 0x07
        if wire_type == 0:
            val, offset = decode_varint(data, offset)
            fields.setdefault(field_num, []).append(val)
        elif wire_type == 2:
            length, offset = decode_varint(data, offset)
            val = data[offset : offset + length]
            offset += length
            fields.setdefault(field_num, []).append(val)
        else:
            raise ValueError(f"Unsupported wire type: {wire_type}")
    return fields

# --- DFHack RPC Framing ---
def recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("Socket closed by DFHack")
        buf.extend(chunk)
    return bytes(buf)

def send_rpc(sock: socket.socket, msg_id: int, payload: bytes) -> bytes:
    # Header: int16 msg_id, 2 bytes padding, int32 payload_size (little-endian)
    header = struct.pack("<h2xi", msg_id, len(payload))
    sock.sendall(header + payload)

    while True:
        resp_header = recv_exact(sock, 8)
        resp_id, resp_size = struct.unpack("<h2xi", resp_header)

        if resp_id == -2:  # RPC_REPLY_FAIL: resp_size is the error code, no body
            raise RuntimeError(f"RPC call failed (error code: {resp_size})")

        resp_body = recv_exact(sock, resp_size) if resp_size > 0 else b""

        if resp_id == -1:  # RPC_REPLY_RESULT
            return resp_body
        elif resp_id == -3:  # RPC_MESSAGE_TEXT (console output)
            text_fields = decode_fields(resp_body)
            for fragment in text_fields.get(1, []):
                print("[DFHack]", fragment.decode("utf-8", errors="replace"), end="")

def main():
    with socket.create_connection((HOST, PORT), timeout=5) as sock:
        # 1. Handshake: "DFHack?\n" + int32 version 1
        sock.sendall(b"DFHack?\n" + struct.pack("<i", 1))
        magic = recv_exact(sock, 8)
        (version,) = struct.unpack("<i", recv_exact(sock, 4))
        if magic != b"DFHack!\n":
            raise RuntimeError(f"Invalid handshake response: {magic!r}")
        print(f"Connected to DFHack RPC (protocol v{version})")

        # 2. BindMethod (ID 0): CoreBindRequest { method="RunLua", input_msg="dfproto.CoreRunLuaRequest", output_msg="dfproto.StringListMessage" }
        bind_req = (
            encode_field_string(1, "RunLua")
            + encode_field_string(2, "dfproto.CoreRunLuaRequest")
            + encode_field_string(3, "dfproto.StringListMessage")
        )
        bind_resp = decode_fields(send_rpc(sock, 0, bind_req))
        run_lua_id = bind_resp[1][0]  # CoreBindReply.assigned_id
        print(f"Bound RunLua to method ID: {run_lua_id}")

        # 3. Call RunLua: CoreRunLuaRequest { module="internal/my-mod/rpc", function="greet", arguments=["Urist", "2"] }
        lua_req = (
            encode_field_string(1, "rpc.dfcompanion")
            + encode_field_string(2, "budget_directory")
        )
        lua_resp = decode_fields(send_rpc(sock, run_lua_id, lua_req))
        results = [r.decode("utf-8") for r in lua_resp.get(1, [])]
        print("RunLua return values:", results)

if __name__ == "__main__":
    main()

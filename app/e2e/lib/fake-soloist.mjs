// Small RFC6455 text-frame fixture for the Windows WinHTTP client.
import { createHash } from 'node:crypto';
export function upgrade(req, socket, start) {
  const key = req.headers['sec-websocket-key'];
  if (req.url !== '/' || !key || key.length !== 24) return socket.destroy();
  const accept = createHash('sha1').update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ' + accept + '\r\n\r\n');
  socket.on('error', () => socket.destroy());
  const send = event => {
    const b = Buffer.from(JSON.stringify(event));
    if (b.length > 524288) return socket.destroy();
    if (b.length > 65535) {
      const header = Buffer.alloc(10);
      header[0] = 129;
      header[1] = 127;
      header.writeBigUInt64BE(BigInt(b.length), 2);
      return socket.write(Buffer.concat([header, b]));
    }
    socket.write(Buffer.concat([Buffer.from(b.length < 126 ? [129,b.length] : [129,126,b.length >> 8,b.length & 255]),b]));
  };
  const command = start(send);
  let bytes = Buffer.alloc(0);
  socket.on('data', data => {
    if (bytes.length + data.length > 65536) return socket.destroy();
    bytes = Buffer.concat([bytes,data]);
    while (bytes.length >= 6) {
      const opcode = bytes[0] & 15;
      // WinHTTP sends a WebSocket keepalive ping when idle. Control frames
      // are not JSON commands, and a valid ping must receive a matching pong.
      if ((bytes[0] & 240) !== 128 || ![1,8,9,10].includes(opcode) || !(bytes[1] & 128)) return socket.destroy();
      const len = bytes[1] & 127, n = len === 126 ? bytes.readUInt16BE(2) : len, at = len === 126 ? 4 : 2;
      if (len === 127 || n > 8192 || (opcode !== 1 && len > 125)) return socket.destroy();
      if (bytes.length < at+4+n) return;
      const payload = bytes.subarray(at+4,at+4+n);
      for (let i=0;i<n;i++) payload[i] ^= bytes[at+i%4];
      bytes = bytes.subarray(at+4+n);
      if (opcode === 9) {
        socket.write(Buffer.concat([Buffer.from([138,n]),payload]));
      } else if (opcode === 8) {
        socket.end(Buffer.concat([Buffer.from([136,n]),payload]));
        return;
      } else if (opcode === 1) {
        try { command(JSON.parse(payload.toString())); } catch { return socket.destroy(); }
      }
    }
  });
}

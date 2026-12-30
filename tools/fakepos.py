"""A made-up POS website for trying Kiosk Browser. Standard library only.

  python tools/fakepos.py [port]        then open http://localhost:<port>/

Add to the address, joined with &:
  auto   makes a sale by itself, then one every 5 seconds
  ws     the sale is also announced over a websocket
  sse    and in an event stream from the server
  frame  the card form is a frame from another site (127.0.0.1 instead of localhost)
  sw     a service worker answers the product list
  nav    leaves for a receipt page the moment the payment is answered, comes back, and again
  big    also sends and gets a text of 300 KB
  escape tries to get out: a pop-up, a download, a mail program, the location, another site
  who    /who instead of /: tells the server what scripts read about the browser, in the page, a frame from
         another site and a service worker; /heard gives that and the headers of each /who address
  bad    also makes calls that fail: 500, no such server, one that hangs

Every secret it uses contains S3CRET, so searching a log for that word shows a leak.
"""
import base64, hashlib, json, struct, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 5599
sockets, streams = [], []
heard = {}
orders = 10480

PAGE = """<!doctype html><meta charset=utf-8><title>Fake POS</title>
<style>body{font:24px system-ui;margin:40px}button{font:inherit;padding:16px 32px}</style>
<h1>Fake POS</h1><img src=/logo.svg width=80><p id=products></p><button onclick=sale()>Buy for 185.50</button><pre id=out></pre>
<script>
const q = new URLSearchParams(location.search), out = document.getElementById('out')
const post = (url, body) => fetch(url, {method:'POST', body:JSON.stringify(body),
  headers:{'Content-Type':'application/json','Authorization':'Bearer S3CRET-auth','X-Device-Token':'S3CRET-device'}}).then(r => r.json())
async function sale() {
  const total = 185.5, tendered = 200
  const r = await post('/api/checkout?token=S3CRET-query', {items:[{sku:'HALO-1',qty:2,price:92.75}], total, tendered,
    pin:'S3CRET-pin', card:{cardNumber:'S3CRET-pan', cvv:'S3CRET-cvv'}})
  if (q.has('nav')) { location.href = '/receipt?order=' + r.order; return }
  out.textContent += `${r.order}: total ${r.total}, change ${r.change}\\n`
}
async function start() {
  await post('/api/login', {user:'kiosk-1', password:'S3CRET-password'})
  if (q.has('sw')) { await navigator.serviceWorker.register('/sw.js'); await navigator.serviceWorker.ready }
  document.getElementById('products').textContent = (await (await fetch('/api/products')).json()).map(p => p.name).join(', ')
  await fetch('/old-prices')
  if (q.has('ws')) { const s = new WebSocket(`ws://${location.host}/live?access_token=S3CRET-ws`); s.onmessage = m => out.textContent += 'live ' + m.data + '\\n' }
  if (q.has('sse')) new EventSource('/stream').addEventListener('paid', m => out.textContent += 'event ' + m.data + '\\n')
  if (q.has('frame')) { const f = document.createElement('iframe'); f.src = `http://127.0.0.1:${location.port}/card`; document.body.append(f) }
  if (q.has('big')) await post('/api/echo', {pin:'S3CRET-big', filler:'x'.repeat(300000), total:77.25})
  if (q.has('bad')) { fetch('/api/broken'); fetch('http://nothing.invalid/x').catch(() => {}); fetch('/api/hang').catch(() => {}); console.error('made-up page error') }
  if (q.has('escape')) {
    navigator.geolocation.getCurrentPosition(() => out.textContent += 'located', e => out.textContent += 'no location ')
    const go = (href, more) => { const a = Object.assign(document.createElement('a'), {href, ...more}); document.body.append(a); a.click() }
    go('/logo.svg', {download:'logo.svg'}); setTimeout(() => go('mailto:a@b.c'), 700); setTimeout(() => go(`http://till:S3CRET-login@127.0.0.1:${location.port}/card`), 1100); setTimeout(() => go('/receipt?stay', {target:'_blank'}), 1500)
  }
  if (q.has('auto')) { await sale(); setInterval(sale, 5000) }
}
start()
</script>"""
WHO = """<!doctype html>Who<script>
const n = navigator, d = n.userAgentData
fetch('/who/read' + location.search, {method:'POST', body:JSON.stringify({agent:n.userAgent, platform:n.platform, brands:d ? d.brands.map(b => b.brand) : [], mobile:!!d && d.mobile})})
if (location.pathname === '/who') {
  document.body.append(Object.assign(document.createElement('iframe'), {src:`http://127.0.0.1:${location.port}/who/frame${location.search}`}))
  n.serviceWorker.register('/who/worker.js' + location.search)
}</script>"""
CARD = """<!doctype html>Card form (another site)<script>
fetch('/api/pay', {method:'POST', body:new URLSearchParams({amount:'185.50', cardNumber:'S3CRET-frame'})})</script>"""
SW = """self.addEventListener('install', () => skipWaiting())
self.addEventListener('activate', e => e.waitUntil(clients.claim()))
self.addEventListener('fetch', e => { if (e.request.url.endsWith('/api/products')) e.respondWith(fetch('/api/products?via=worker')) })"""


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, body, kind="application/json", status=200, headers=()):
        body = body if isinstance(body, str) else json.dumps(body)
        body = body.encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for name, value in headers:
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = self.path.split("?")[0]
        if path.startswith("/who"):
            heard[self.path] = {name.lower(): value for name, value in self.headers.items()}
        if path == "/who":
            self.answer(WHO, "text/html")
        elif path == "/who/frame":
            self.answer("<!doctype html>Frame", "text/html")
        elif path == "/who/worker.js":
            self.answer("fetch('/who/from-worker' + location.search)", "text/javascript")
        elif path == "/heard":
            self.answer(heard)
        elif path == "/":
            self.answer(PAGE, "text/html; charset=utf-8")
        elif path == "/card":
            self.answer(CARD, "text/html")
        elif path == "/sw.js":
            self.answer(SW, "text/javascript")
        elif path == "/logo.svg":
            self.answer('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><circle cx="4" cy="4" r="4"/></svg>', "image/svg+xml")
        elif path == "/api/products":
            self.answer([{"sku": "HALO-1", "name": "Halo-halo", "price": 92.75}])
        elif path == "/old-prices":
            self.answer("", status=302, headers=[("Location", "/new-prices")])
        elif path == "/new-prices":
            self.answer({"HALO-1": 92.75})
        elif path == "/api/broken":
            self.answer({"error": "printer on fire"}, status=500)
        elif path == "/api/hang":
            time.sleep(90)
            self.answer({})
        elif path == "/receipt":
            self.answer("<!doctype html>Thank you<script>location.search.includes('stay') || setTimeout(() => location.href = '/?auto&nav', 100)</script>", "text/html")
        elif path == "/live":
            self.websocket()
        elif path == "/stream":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Connection", "close")
            self.end_headers()
            streams.append(self.wfile)
            time.sleep(600)
        else:
            self.answer({}, status=404)

    def do_POST(self):
        global orders
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        path = self.path.split("?")[0]
        if path == "/who/read":
            heard[self.path] = json.loads(body)
            self.answer({})
        elif path == "/api/login":
            self.answer({"access_token": "S3CRET-access", "name": "Kiosk 1"}, headers=[("Set-Cookie", "sid=S3CRET-cookie; Path=/; HttpOnly")])
        elif path == "/api/checkout":
            sale = json.loads(body)
            orders += 1
            done = {"order": f"ORD-{orders}", "total": sale["total"], "tendered": sale["tendered"], "change": round(sale["tendered"] - sale["total"], 2)}
            announce(json.dumps({"paid": done, "token": "S3CRET-live"}))
            self.answer(done)
        elif path == "/api/echo":
            self.answer(body.decode())
        elif path == "/api/pay":
            self.answer({"approved": True})
        else:
            self.answer({}, status=404)

    def websocket(self):
        key = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", base64.b64encode(hashlib.sha1(key.encode()).digest()).decode())
        self.end_headers()
        sockets.append(self.wfile)
        self.rfile.read(1)  # until the page goes away
        self.close_connection = True


def announce(message):
    data = message.encode()
    size = bytes([len(data)]) if len(data) < 126 else b"\x7e" + struct.pack(">H", len(data))
    for socket in list(sockets):
        try:
            socket.write(b"\x81" + size + data)
            socket.flush()
        except OSError:
            sockets.remove(socket)
    for stream in list(streams):
        try:
            stream.write(f"event: paid\ndata: {message}\n\n".encode())
            stream.flush()
        except OSError:
            streams.remove(stream)


if __name__ == "__main__":
    print(f"http://localhost:{PORT}/", flush=True)
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()

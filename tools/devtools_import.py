"""Does Edge open it? Feeds .har files to the import code of Edge's own developer tools, in a headless Edge of its own.

  python tools/devtools_import.py incident.har       (needs `pip install websockets`)
"""
import asyncio, json, pathlib, subprocess, sys, tempfile, time, urllib.request
import websockets

EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
PORT = 9377
IMPORT = """(async () => {
  const HAR = await import('devtools://devtools/bundled/models/har/har.js')
  const requests = HAR.Importer.Importer.requestsFromHARLog(new HAR.HARFormat.HARRoot(JSON.parse(%s)).log)
  let read = 0
  for (const request of requests) { await request.requestFormData(); if ((await request.requestContentData()).text) read++ }
  return `${requests.length} requests, ${read} with an answer to read`
})()"""


async def main(files):
    for _ in range(60):
        try:
            browser = json.load(urllib.request.urlopen(f"http://127.0.0.1:{PORT}/json/version"))
            break
        except OSError:
            time.sleep(0.25)
    async with websockets.connect(browser["webSocketDebuggerUrl"], max_size=None) as socket:
        count = 0

        async def call(method, session=None, **params):
            nonlocal count
            count += 1
            await socket.send(json.dumps({"id": count, "method": method, "params": params} | ({"sessionId": session} if session else {})))
            while (answer := json.loads(await asyncio.wait_for(socket.recv(), 30))).get("id") != count:
                pass
            return answer["result"]

        target = await call("Target.createTarget", url="devtools://devtools/bundled/devtools_app.html")
        session = (await call("Target.attachToTarget", targetId=target["targetId"], flatten=True))["sessionId"]
        await asyncio.sleep(2)
        wrong = 0
        for file in files:
            text = json.dumps(pathlib.Path(file).read_text("utf-8"))
            answer = await call("Runtime.evaluate", session, expression=IMPORT % text, awaitPromise=True, returnByValue=True)
            fault = answer.get("exceptionDetails")
            wrong += bool(fault)
            print(browser["Browser"], file, fault["exception"].get("description", fault["text"]) if fault else answer["result"]["value"])
        await call("Browser.close")
        return wrong


with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
    edge = subprocess.Popen(
        [EDGE, "--headless=new", f"--remote-debugging-port={PORT}", "--remote-allow-origins=*", f"--user-data-dir={profile}", "--no-first-run", "about:blank"],
        stderr=subprocess.DEVNULL,
    )
    try:
        sys.exit(asyncio.run(main(sys.argv[1:])))
    finally:
        try:
            edge.wait(8)
        except subprocess.TimeoutExpired:
            edge.kill()

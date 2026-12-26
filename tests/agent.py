import base64, json, subprocess, time

from client import TOOL


class Agent:
    def __init__(self):
        self.process = subprocess.Popen([str(TOOL), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        self.count = 0
        self.hello = self.ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "test", "version": "1"})
        self.process.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
        self.name = f"mcp-{self.process.pid}-"

    def ask(self, method, **params):
        self.count += 1
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.count, "method": method, "params": params}) + "\n")
        self.process.stdin.flush()
        reply = json.loads(self.process.stdout.readline())
        assert reply["id"] == self.count, reply
        return reply.get("result") or reply

    def use(self, tool_name, /, **arguments):
        result = self.ask("tools/call", name=tool_name, arguments=arguments)
        if result.get("isError"):
            raise RuntimeError(result["content"][0]["text"])
        first = result["content"][0]
        return base64.b64decode(first["data"]) if first["type"] == "image" else first["text"]

    def point(self, name, seconds=10):
        until = time.time() + seconds
        while time.time() < until:
            for one in json.loads(self.use("elements"))["elements"]:
                if one["name"] == name:
                    return {"x": one["x"], "y": one["y"]}
            time.sleep(0.2)
        raise RuntimeError(f"{name} not found")

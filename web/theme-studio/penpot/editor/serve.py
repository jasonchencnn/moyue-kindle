"""Serve a pinned Penpot workspace bundle plus the local-only Moyue adapter."""
import argparse
import io
from pathlib import Path
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit, unquote

HERE = Path(__file__).resolve().parent
PLUGIN_FILES = {"plugin.js", "play.js", "manifest.json", "icon.svg", "ui.html", "style.css", "ui.js", "preview.js"}
EDITOR_FILES = {"workspace.mjs", "chrome.css", "clock.transit.json", "media-worker.js", "module-panel.mjs", "modules.mjs", "module-home.transit.json"}

class Workspace(SimpleHTTPRequestHandler):
    def reply(self, data, mime):
        body = data.encode() if isinstance(data, str) else data
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        return io.BytesIO(body)

    def send_head(self):
        route = unquote(urlsplit(self.path).path)
        host = self.headers.get("Host", "")
        if host not in {"localhost:8773", "127.0.0.1:8773"} or ".." in Path(route).parts:
            self.send_error(404)
            return
        if host == "localhost:8773":
            name = route.removeprefix("/binding/")
            if not route.startswith("/binding/") or name not in PLUGIN_FILES:
                self.send_error(404)
                return
            self.directory = str(HERE.parent)
            self.path = "/" + name
            if name in {"plugin.js","play.js"}:
                uri = "http://localhost:8773/binding/ui.html" + ("?play=1" if name == "play.js" else "")
                code = (HERE.parent / "plugin.js").read_text().replace("http://127.0.0.1:8772/ui.html", uri)
                return self.reply(code, "text/javascript")
            return super().send_head()
        if route == "/":
            template = (runtime / "index.html").read_text()
            start = template.index('      import { init }')
            end = template.index("</script>", start)
            template = template[:start] + 'import "/workspace.mjs";\n' + template[end:]
            template = template.replace('</head>', '<link rel="stylesheet" href="/chrome.css"></head>')
            return self.reply(template, "text/html; charset=utf-8")
        if route == "/js/main.js":
            # Expose the pinned workspace's existing plugin context to the first-party inspector.
            native = (runtime / "js/main.js").read_bytes()
            return self.reply(native + b"\nexport { $app$plugins$api$create_context$$ as createThemeContext };\n", "text/javascript")
        if route == "/js/config.js":
            return self.reply("var penpotPublicURI=location.origin;var penpotFlags='disable-registration disable-admin-console disable-google-fonts-provider disable-login-with-password';", "text/javascript")
        if route.removeprefix("/") in EDITOR_FILES:
            self.directory = str(HERE)
        elif route.split("/")[1] not in {"js","css","fonts","images"} and route not in {"/LICENSE", "/rasterizer.html"}:
            self.send_error(404)
            return
        else:
            self.directory = str(runtime)
        return super().send_head()

    def end_headers(self):
        if self.headers.get("Host") == "localhost:8773":
            self.send_header("Access-Control-Allow-Origin", "http://127.0.0.1:8773")
        super().end_headers()

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runtime", type=Path, help="2.19.5 frontend /var/www/app directory")
    runtime = parser.parse_args().runtime.resolve()
    if (runtime / "version.txt").read_text().strip() != "2.19.5":
        parser.error("requires Penpot 2.19.5 frontend assets")
    ThreadingHTTPServer(("127.0.0.1", 8773), Workspace).serve_forever()

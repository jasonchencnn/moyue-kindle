"""Fingerprint acceptance inputs and local crengine baseline sources."""
from hashlib import sha256
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EXCLUDED = {".git", "target", "__pycache__", ".DS_Store"}


def fingerprint(*sources):
    files = []
    for name in sources:
        source = ROOT / name
        if source.is_dir():
            files.extend(
                path for path in source.rglob("*")
                if path.is_file() and EXCLUDED.isdisjoint(path.relative_to(source).parts)
            )
        else:
            files.append(source)
    digest = sha256()
    for path in sorted(files, key=lambda item: item.relative_to(ROOT).as_posix()):
        relative = path.relative_to(ROOT).as_posix()
        digest.update(f"{relative} {sha256(path.read_bytes()).hexdigest()}\n".encode("utf-8"))
    return digest.hexdigest()


if __name__ == "__main__":
    print("moyue=" + fingerprint(
        "moyue-engine/Cargo.toml", "moyue-engine/Cargo.lock", "moyue-engine/src",
        "moyue-engine/tests", "moyue-engine/benchmarks",
        "moyue-sdk/Cargo.toml", "moyue-sdk/Cargo.lock", "moyue-sdk/src", "moyue-sdk/tests",
        "moyue-sdk-ffi/Cargo.toml", "moyue-sdk-ffi/src",
        "test-books/墨阅注释测试书.epub", "test-books/音标与词典测试书.epub",
        "engine/fixtures/fine_duokan.epub", "engine/fixtures/alice.epub",
    ))
    print("baseline=" + fingerprint(
        "Cargo.toml", "platform/Cargo.toml", "platform/src", "core/Cargo.toml", "core/src",
        "engine/Cargo.toml", "engine/build.rs", "engine/shim.cpp", "engine/shim.h",
        "engine/src", "engine/assets", "engine/cmake", "engine/patches",
        "engine/vendor/koreader-crengine", "engine/vendor/lunasvg",
    ))

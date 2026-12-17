# 墨阅 SDK C ABI

此 crate 独立于仓库根 workspace。默认构建覆盖 SQLite、认证、配对、同步与存储接口。带排版引擎的动态库使用 `--features crengine`。

```sh
cargo test --manifest-path moyue-sdk-ffi/Cargo.toml
cargo test --manifest-path moyue-sdk-ffi/Cargo.toml --features crengine
cargo build --manifest-path moyue-sdk-ffi/Cargo.toml --features crengine
```

C 声明见 [moyue_sdk_ffi.h](include/moyue_sdk_ffi.h)。调用方传入 UTF-8 NUL 结尾字符串，并使用 `sdk_string_free` 释放每个返回值。返回值使用 `{"ok":true,"data":...}` 或 `{"ok":false,"error":{"code":...,"message":...}}`。HTTP 错误同时携带数字 `status`。

- `sdk_open` 接收 `database_path`、`api_base`、`auth_base` 和可选的 `anon_key`，返回一个 profile 句柄。
- `sdk_call` 接收 profile 句柄、Rust SDK 方法名和 JSON 对象。字段采用 SDK 的 snake_case，方法名和字段见 [dispatch.rs](src/dispatch.rs)。无参数调用传入 `{}`。
- `reader_open` 在 profile 内返回阅读器句柄。阅读页为零基索引，书库 DTO 的 `current_page` 为一基索引。`reader_render_page` 的 `rgba_base64` 存储 RGBA8888，`stride` 为每行字节数。
- `sdk_close` 释放 profile 及其中的阅读器。关闭后，调用方须重新打开 profile 才能操作。

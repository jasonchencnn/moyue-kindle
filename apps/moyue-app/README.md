# 墨阅多端应用

Flutter 桌面端包含书库、阅读器、阅读辅助、墨阅云、账号与 Kindle 配对，以及外观工作室。外观主题、书架版式、阅读版式、进度条和阅读纸色独立切换。`lib/mobile/mobile_shell.dart` 是 APP-MOBILE-001 的共享状态接入点。

## 本地运行

在本目录运行：

```sh
flutter pub get
flutter run -d macos
```

默认打开本地演示书库。支持导入本地 UTF-8 TXT，书库索引、进度和批注保存在应用数据目录。邮箱登录、云用量、同步、设备配对和翻译使用本地演示数据。

## 原生 SDK

在仓库根目录编译带排版引擎的原生库。`moyue-engine` 是默认特性，因此默认构建（包括 Android arm64）不会产出无引擎的空壳库；只有显式关闭默认特性时才需要另选后端。

```sh
cargo build --manifest-path moyue-sdk-ffi/Cargo.toml

# 可选：改用 crengine-ng 后端
cargo build --manifest-path moyue-sdk-ffi/Cargo.toml --no-default-features --features crengine
```

在 Flutter 应用目录运行。示例假定本地服务端口为 3000。

```sh
flutter run -d macos \
  --dart-define="MOYUE_SDK_LIBRARY=$(pwd)/../../moyue-sdk-ffi/target/debug/libmoyue_sdk_ffi.dylib" \
  --dart-define=MOYUE_API_BASE=http://127.0.0.1:3000/api \
  --dart-define=MOYUE_AUTH_BASE=http://127.0.0.1:3000
```

`MOYUE_API_BASE` 包含 `/api`，`MOYUE_AUTH_BASE` 为认证服务根地址。可选的 `MOYUE_ANON_KEY` 只接收服务端公开的匿名 key。可通过 `MOYUE_FONT_FILES` 指定以 `|` 分隔的字体文件路径。原生模式通过 SDK 连接账号、墨阅云和 Kindle 配对。坚果云、云书源、Z-Library 与在线 AI 翻译在本波保留状态和界面入口。

## 验证

```sh
flutter analyze
flutter test
flutter test test/sdk_test.dart \
  --dart-define="MOYUE_TEST_NATIVE_LIBRARY=$(pwd)/../../moyue-sdk-ffi/target/debug/libmoyue_sdk_ffi.dylib"
```

原生适配器在 Dart isolate 内完成 SDK I/O。双页右页在临时本地配置中渲染，左页保存到用户书库的阅读位置。桌面全局搜索用 `⌘/Ctrl+F`，阅读时用方向键或 `Space` 翻页，用 `Esc` 关闭阅读辅助或返回书库。


<details>
<summary>演示主书封素材</summary>

[建筑摄影](assets/covers/architecture.jpg) 由内置 ImageGen 生成。生成提示词如下。

> Use case: photorealistic-natural. One portrait editorial black-and-white architectural photograph, for the full-bleed hardcover of an independent Chinese literary essay collection in an avant-garde museum reading app. An abstract brutalist concrete museum stairway, stacked angular poured-plaster planes, diagonal late-afternoon shadows and a restrained analog fine-art print grain. Composition has a strong monolithic form in the lower half and deep neutral charcoal tonal space near the top for separate typography. Straight photographic perspective, high contrast but soft midtones, quietly monumental. Portrait 2:3. Photograph only, zero typography, people, branding, frames or watermark.

</details>

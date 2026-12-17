#include "flutter_window.h"

#include <flutter/standard_method_codec.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string>

#include "flutter/generated_plugin_registrant.h"

namespace {

constexpr wchar_t kChildWindowOwnerProp[] = L"MoyueFlutterWindowOwner";
constexpr int kStealthMinLogicalWidth = 360;
constexpr int kStealthMinLogicalHeight = 260;
constexpr double kStealthResizeBorderLogicalPx = 6.0;

bool TryGetBool(const flutter::EncodableMap& map, const char* key, bool* out) {
  auto it = map.find(flutter::EncodableValue(key));
  if (it == map.end()) {
    return false;
  }
  const auto* value = std::get_if<bool>(&it->second);
  if (value == nullptr) {
    return false;
  }
  *out = *value;
  return true;
}

bool TryGetFiniteDouble(const flutter::EncodableMap& map, const char* key,
                        double* out) {
  auto it = map.find(flutter::EncodableValue(key));
  if (it == map.end()) {
    return false;
  }
  double parsed = 0.0;
  if (const auto* dbl = std::get_if<double>(&it->second)) {
    parsed = *dbl;
  } else if (const auto* i32 = std::get_if<int32_t>(&it->second)) {
    parsed = static_cast<double>(*i32);
  } else if (const auto* i64 = std::get_if<int64_t>(&it->second)) {
    parsed = static_cast<double>(*i64);
  } else {
    return false;
  }
  if (!std::isfinite(parsed)) {
    return false;
  }
  *out = parsed;
  return true;
}

LONG ScaleLogical(double logical_px, double scale_factor) noexcept {
  return static_cast<LONG>(std::lround(logical_px * scale_factor));
}

}  // namespace

FlutterWindow::FlutterWindow(const flutter::DartProject& project)
    : project_(project) {}

FlutterWindow::~FlutterWindow() {}

bool FlutterWindow::OnCreate() {
  if (!Win32Window::OnCreate()) {
    return false;
  }

  RECT frame = GetClientArea();

  // The size here must match the window dimensions to avoid unnecessary surface
  // creation / destruction in the startup path.
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  // Ensure that basic setup of the controller was successful.
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    return false;
  }
  RegisterPlugins(flutter_controller_->engine());
  RegisterStealthChannel();

  HWND child_hwnd = flutter_controller_->view()->GetNativeWindow();
  SetChildContent(child_hwnd);
  InstallChildWindowProc(child_hwnd);

  flutter_controller_->engine()->SetNextFrameCallback([this]() {
    this->Show();
  });

  // Flutter can complete the first frame before the "show window" callback is
  // registered. The following call ensures a frame is pending to ensure the
  // window is shown. It is a no-op if the first frame hasn't completed yet.
  flutter_controller_->ForceRedraw();

  return true;
}

void FlutterWindow::OnDestroy() {
  RestoreChildWindowProc();
  if (stealth_channel_) {
    stealth_channel_->SetMethodCallHandler(nullptr);
    stealth_channel_.reset();
  }
  if (flutter_controller_) {
    flutter_controller_ = nullptr;
  }

  Win32Window::OnDestroy();
}

LRESULT CALLBACK FlutterWindow::ChildWindowProc(HWND hwnd, UINT message,
                                                WPARAM wparam,
                                                LPARAM lparam) noexcept {
  auto* owner = reinterpret_cast<FlutterWindow*>(
      GetPropW(hwnd, kChildWindowOwnerProp));
  if (owner == nullptr || owner->original_child_wndproc_ == nullptr) {
    return DefWindowProcW(hwnd, message, wparam, lparam);
  }

  WNDPROC original_proc = owner->original_child_wndproc_;
  if (message == WM_NCHITTEST) {
    POINT screen_point{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
    if (owner->HitTestStealthPoint(owner->GetHandle(), screen_point)
            .has_value()) {
      return HTTRANSPARENT;
    }
  } else if (message == WM_NCDESTROY) {
    owner->RestoreChildWindowProc();
  }

  return CallWindowProcW(original_proc, hwnd, message, wparam, lparam);
}

void FlutterWindow::RegisterStealthChannel() {
  stealth_channel_ =
      std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
          flutter_controller_->engine()->messenger(), "moyue/window_stealth",
          &flutter::StandardMethodCodec::GetInstance());

  stealth_channel_->SetMethodCallHandler(
      [this](const flutter::MethodCall<flutter::EncodableValue>& call,
             std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>>
                 result) { HandleStealthMethodCall(call, std::move(result)); });
}

void FlutterWindow::InstallChildWindowProc(HWND child_hwnd) {
  if (child_hwnd == nullptr || child_hwnd_ == child_hwnd) {
    return;
  }
  RestoreChildWindowProc();
  SetPropW(child_hwnd, kChildWindowOwnerProp, reinterpret_cast<HANDLE>(this));
  LONG_PTR previous = SetWindowLongPtrW(
      child_hwnd, GWLP_WNDPROC,
      reinterpret_cast<LONG_PTR>(&FlutterWindow::ChildWindowProc));
  if (previous != 0) {
    child_hwnd_ = child_hwnd;
    original_child_wndproc_ = reinterpret_cast<WNDPROC>(previous);
  } else {
    RemovePropW(child_hwnd, kChildWindowOwnerProp);
  }
}

void FlutterWindow::RestoreChildWindowProc() {
  if (child_hwnd_ == nullptr) {
    return;
  }
  HWND target = child_hwnd_;
  WNDPROC original = original_child_wndproc_;
  child_hwnd_ = nullptr;
  original_child_wndproc_ = nullptr;
  if (IsWindow(target)) {
    if (original != nullptr) {
      SetWindowLongPtrW(target, GWLP_WNDPROC,
                        reinterpret_cast<LONG_PTR>(original));
    }
    RemovePropW(target, kChildWindowOwnerProp);
  }
}

void FlutterWindow::HandleStealthMethodCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  if (GetHandle() == nullptr) {
    result->Error("window_unavailable", "Main window handle is unavailable.");
    return;
  }

  const std::string& method = call.method_name();
  if (method == "setStealthMode") {
    const auto* args =
        call.arguments() != nullptr
            ? std::get_if<flutter::EncodableMap>(call.arguments())
            : nullptr;
    bool enabled = false;
    bool adjusting = false;
    bool always_on_top = false;
    if (args == nullptr || !TryGetBool(*args, "enabled", &enabled) ||
        !TryGetBool(*args, "adjusting", &adjusting) ||
        !TryGetBool(*args, "alwaysOnTop", &always_on_top)) {
      result->Error("invalid_arguments", "Missing or invalid stealth options.");
      return;
    }

    std::optional<DragBar> drag_bar;
    auto drag_it = args->find(flutter::EncodableValue("dragBar"));
    if (drag_it != args->end() && !drag_it->second.IsNull()) {
      const auto* drag_map =
          std::get_if<flutter::EncodableMap>(&drag_it->second);
      DragBar parsed{};
      if (drag_map != nullptr &&
          TryGetFiniteDouble(*drag_map, "left", &parsed.left) &&
          TryGetFiniteDouble(*drag_map, "top", &parsed.top) &&
          TryGetFiniteDouble(*drag_map, "right", &parsed.right) &&
          TryGetFiniteDouble(*drag_map, "height", &parsed.height) &&
          parsed.left >= 0.0 && parsed.top >= 0.0 && parsed.right >= 0.0 &&
          parsed.height > 0.0) {
        drag_bar = parsed;
      }
    }

    if (enabled && adjusting && !drag_bar.has_value()) {
      result->Error("invalid_drag_bar",
                    "Valid dragBar geometry is required while adjusting.");
      return;
    }

    ApplyStealthMode(enabled, adjusting, always_on_top,
                     adjusting ? drag_bar : std::nullopt);
    result->Success();
    return;
  }

  if (method == "resize") {
    const auto* preset =
        call.arguments() != nullptr
            ? std::get_if<std::string>(call.arguments())
            : nullptr;
    if (preset == nullptr) {
      result->Error("invalid_size", "Size preset must be a string.");
      return;
    }

    int logical_width = 0;
    int logical_height = 0;
    if (*preset == "small") {
      logical_width = 380;
      logical_height = 480;
    } else if (*preset == "medium") {
      logical_width = 560;
      logical_height = 660;
    } else if (*preset == "wide") {
      logical_width = 760;
      logical_height = 340;
    } else {
      result->Error("invalid_size", "Unsupported stealth size preset.");
      return;
    }

    if (stealth_enabled_ && stealth_drag_bar_.has_value()) {
      ResizeStealthWindow(logical_width, logical_height);
    }
    result->Success();
    return;
  }

  if (method == "bossHide") {
    BossHide();
    result->Success();
    return;
  }

  if (method == "bossRestore") {
    BossRestore();
    result->Success();
    return;
  }

  result->NotImplemented();
}

void FlutterWindow::ApplyStealthMode(bool enabled, bool adjusting,
                                     bool always_on_top,
                                     const std::optional<DragBar>& drag_bar) {
  HWND hwnd = GetHandle();
  if (hwnd == nullptr) {
    return;
  }

  if (!enabled) {
    stealth_enabled_ = false;
    stealth_adjusting_ = false;
    stealth_drag_bar_.reset();

    if (!saved_window_state_.has_value()) {
      return;
    }

    const SavedWindowState original = *saved_window_state_;
    saved_window_state_.reset();

    LONG_PTR live_visible = GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE;
    LONG_PTR restored_style =
        (original.style & ~static_cast<LONG_PTR>(WS_VISIBLE)) | live_visible;
    SetWindowLongPtrW(hwnd, GWL_STYLE, restored_style);
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, original.ex_style);

    HWND z_order = (original.ex_style & WS_EX_TOPMOST) != 0 ? HWND_TOPMOST
                                                            : HWND_NOTOPMOST;
    if (!IsIconic(hwnd)) {
      const RECT& rect = original.window_rect;
      SetWindowPos(hwnd, z_order, rect.left, rect.top, rect.right - rect.left,
                   rect.bottom - rect.top, SWP_FRAMECHANGED | SWP_NOACTIVATE);
      if (original.was_maximized) {
        ShowWindow(hwnd, SW_MAXIMIZE);
      }
    } else {
      SetWindowPos(hwnd, z_order, 0, 0, 0, 0,
                   SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
    return;
  }

  if (!saved_window_state_.has_value()) {
    SavedWindowState snapshot{};
    snapshot.style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    snapshot.ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    snapshot.was_maximized = (IsZoomed(hwnd) != FALSE);
    WINDOWPLACEMENT placement{};
    placement.length = sizeof(placement);
    if (snapshot.was_maximized && GetWindowPlacement(hwnd, &placement)) {
      snapshot.window_rect = placement.rcNormalPosition;
    } else {
      GetWindowRect(hwnd, &snapshot.window_rect);
    }
    saved_window_state_ = snapshot;
    if (snapshot.was_maximized) {
      ShowWindow(hwnd, SW_RESTORE);
    }
  }

  stealth_enabled_ = true;
  stealth_adjusting_ = adjusting;
  stealth_drag_bar_ = adjusting ? drag_bar : std::nullopt;

  constexpr LONG_PTR kDecoratedFrameBits =
      WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_BORDER |
      WS_DLGFRAME | WS_THICKFRAME;
  LONG_PTR live_visible = GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE;
  LONG_PTR target_style = (saved_window_state_->style & ~kDecoratedFrameBits) |
                          WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS |
                          live_visible;
  if (adjusting) {
    target_style |= WS_THICKFRAME;
  }

  LONG_PTR target_ex_style = saved_window_state_->ex_style;
  if (always_on_top) {
    target_ex_style |= WS_EX_TOPMOST;
  } else {
    target_ex_style &= ~static_cast<LONG_PTR>(WS_EX_TOPMOST);
  }

  SetWindowLongPtrW(hwnd, GWL_STYLE, target_style);
  SetWindowLongPtrW(hwnd, GWL_EXSTYLE, target_ex_style);

  HWND z_order = always_on_top ? HWND_TOPMOST : HWND_NOTOPMOST;
  SetWindowPos(hwnd, z_order, 0, 0, 0, 0,
               SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
}

void FlutterWindow::ResizeStealthWindow(int logical_width, int logical_height) {
  HWND hwnd = GetHandle();
  if (hwnd == nullptr || IsIconic(hwnd) || IsZoomed(hwnd)) {
    return;
  }

  HMONITOR monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
  MONITORINFO monitor_info{};
  monitor_info.cbSize = sizeof(monitor_info);
  if (!GetMonitorInfoW(monitor, &monitor_info)) {
    return;
  }

  RECT current_rect{};
  if (!GetWindowRect(hwnd, &current_rect)) {
    return;
  }

  const double scale = GetWindowScaleFactor(hwnd);
  const RECT& work = monitor_info.rcWork;
  const LONG work_width = std::max<LONG>(1L, work.right - work.left);
  const LONG work_height = std::max<LONG>(1L, work.bottom - work.top);
  const LONG target_width =
      std::min<LONG>(ScaleLogical(logical_width, scale), work_width);
  const LONG target_height =
      std::min<LONG>(ScaleLogical(logical_height, scale), work_height);

  const LONG max_x = work.right - target_width;
  const LONG max_y = work.bottom - target_height;
  const LONG target_x = std::clamp(current_rect.left, work.left, max_x);
  const LONG target_y = std::clamp(current_rect.top, work.top, max_y);

  SetWindowPos(hwnd, nullptr, target_x, target_y, target_width, target_height,
               SWP_NOZORDER | SWP_NOACTIVATE);
}

void FlutterWindow::BossHide() {
  HWND hwnd = GetHandle();
  if (hwnd == nullptr || boss_hidden_) {
    return;
  }
  boss_hidden_ = true;
  ShowWindow(hwnd, SW_MINIMIZE);
}

void FlutterWindow::BossRestore() {
  HWND hwnd = GetHandle();
  if (hwnd == nullptr) {
    return;
  }
  ShowWindow(hwnd, SW_RESTORE);
  SetForegroundWindow(hwnd);
  NotifyBossRestoredIfNeeded();
}

void FlutterWindow::NotifyBossRestoredIfNeeded() {
  if (!boss_hidden_) {
    return;
  }
  boss_hidden_ = false;
  if (stealth_channel_) {
    stealth_channel_->InvokeMethod("bossRestored", nullptr);
  }
}

double FlutterWindow::GetWindowScaleFactor(HWND hwnd) const noexcept {
  if (hwnd == nullptr) {
    return 1.0;
  }
  HMONITOR monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
  UINT dpi = FlutterDesktopGetDpiForMonitor(monitor);
  return dpi > 0 ? static_cast<double>(dpi) / 96.0 : 1.0;
}

std::optional<LRESULT> FlutterWindow::HitTestStealthPoint(
    HWND hwnd, POINT screen_point) const noexcept {
  if (hwnd == nullptr || !stealth_enabled_ || !stealth_adjusting_ ||
      IsZoomed(hwnd)) {
    return std::nullopt;
  }

  RECT window_rect{};
  if (!GetWindowRect(hwnd, &window_rect)) {
    return std::nullopt;
  }

  const double scale = GetWindowScaleFactor(hwnd);
  const LONG border = std::max<LONG>(
      6L, ScaleLogical(kStealthResizeBorderLogicalPx, scale));

  const bool on_left =
      screen_point.x >= window_rect.left &&
      screen_point.x < window_rect.left + border;
  const bool on_right =
      screen_point.x < window_rect.right &&
      screen_point.x >= window_rect.right - border;
  const bool on_top =
      screen_point.y >= window_rect.top &&
      screen_point.y < window_rect.top + border;
  const bool on_bottom =
      screen_point.y < window_rect.bottom &&
      screen_point.y >= window_rect.bottom - border;

  if (on_top && on_left) return HTTOPLEFT;
  if (on_top && on_right) return HTTOPRIGHT;
  if (on_bottom && on_left) return HTBOTTOMLEFT;
  if (on_bottom && on_right) return HTBOTTOMRIGHT;
  if (on_left) return HTLEFT;
  if (on_right) return HTRIGHT;
  if (on_top) return HTTOP;
  if (on_bottom) return HTBOTTOM;

  if (stealth_drag_bar_.has_value()) {
    POINT client_point = screen_point;
    RECT client_rect{};
    if (ScreenToClient(hwnd, &client_point) &&
        GetClientRect(hwnd, &client_rect)) {
      const DragBar& bar = *stealth_drag_bar_;
      const LONG drag_left =
          client_rect.left + ScaleLogical(bar.left, scale);
      const LONG drag_right =
          client_rect.right - ScaleLogical(bar.right, scale);
      const LONG drag_top =
          client_rect.top + ScaleLogical(bar.top, scale);
      const LONG drag_bottom = drag_top + ScaleLogical(bar.height, scale);
      if (drag_left < drag_right && client_point.x >= drag_left &&
          client_point.x < drag_right && client_point.y >= drag_top &&
          client_point.y < drag_bottom) {
        return HTCAPTION;
      }
    }
  }

  return std::nullopt;
}

LRESULT
FlutterWindow::MessageHandler(HWND hwnd, UINT const message,
                              WPARAM const wparam,
                              LPARAM const lparam) noexcept {
  if (stealth_enabled_) {
    if (message == WM_NCCALCSIZE && wparam == TRUE) {
      return 0;
    }
    if (message == WM_NCHITTEST) {
      POINT screen_point{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      if (auto hit = HitTestStealthPoint(hwnd, screen_point); hit.has_value()) {
        return *hit;
      }
    }
    if (message == WM_GETMINMAXINFO && lparam != 0) {
      auto* min_max = reinterpret_cast<MINMAXINFO*>(lparam);
      const double scale = GetWindowScaleFactor(hwnd);
      min_max->ptMinTrackSize.x =
          ScaleLogical(kStealthMinLogicalWidth, scale);
      min_max->ptMinTrackSize.y =
          ScaleLogical(kStealthMinLogicalHeight, scale);
      return 0;
    }
  }

  // Give Flutter, including plugins, an opportunity to handle window messages.
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam,
                                                      lparam);
    if (result) {
      return *result;
    }
  }

  switch (message) {
    case WM_FONTCHANGE:
      if (flutter_controller_) {
        flutter_controller_->engine()->ReloadSystemFonts();
      }
      break;
    case WM_SIZE:
      if (wparam != SIZE_MINIMIZED && boss_hidden_) {
        NotifyBossRestoredIfNeeded();
      }
      break;
    case WM_ACTIVATE:
      if (LOWORD(wparam) != WA_INACTIVE && !IsIconic(hwnd) && boss_hidden_) {
        NotifyBossRestoredIfNeeded();
      }
      break;
  }

  return Win32Window::MessageHandler(hwnd, message, wparam, lparam);
}

#ifndef RUNNER_FLUTTER_WINDOW_H_
#define RUNNER_FLUTTER_WINDOW_H_

#include <flutter/dart_project.h>
#include <flutter/encodable_value.h>
#include <flutter/flutter_view_controller.h>
#include <flutter/method_channel.h>

#include <memory>
#include <optional>

#include "win32_window.h"

// A window that hosts a Flutter view and the native stealth window channel.
class FlutterWindow : public Win32Window {
 public:
  // Creates a new FlutterWindow hosting a Flutter view running |project|.
  explicit FlutterWindow(const flutter::DartProject& project);
  virtual ~FlutterWindow();

 protected:
  // Win32Window:
  bool OnCreate() override;
  void OnDestroy() override;
  LRESULT MessageHandler(HWND window, UINT const message, WPARAM const wparam,
                         LPARAM const lparam) noexcept override;

 private:
  struct DragBar {
    double left = 0.0;
    double top = 0.0;
    double right = 0.0;
    double height = 0.0;
  };

  struct SavedWindowState {
    LONG_PTR style = 0;
    LONG_PTR ex_style = 0;
    RECT window_rect{};
    bool was_maximized = false;
  };

  static LRESULT CALLBACK ChildWindowProc(HWND hwnd, UINT message,
                                          WPARAM wparam,
                                          LPARAM lparam) noexcept;

  void RegisterStealthChannel();
  void InstallChildWindowProc(HWND child_hwnd);
  void RestoreChildWindowProc();

  void HandleStealthMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);
  void ApplyStealthMode(bool enabled, bool adjusting, bool always_on_top,
                        const std::optional<DragBar>& drag_bar);
  void ResizeStealthWindow(int logical_width, int logical_height);
  void BossHide();
  void BossRestore();
  void NotifyBossRestoredIfNeeded();

  double GetWindowScaleFactor(HWND hwnd) const noexcept;
  std::optional<LRESULT> HitTestStealthPoint(HWND hwnd,
                                             POINT screen_point) const noexcept;

  // The project to run.
  flutter::DartProject project_;

  // The Flutter instance hosted by this window.
  std::unique_ptr<flutter::FlutterViewController> flutter_controller_;

  // Native channel handling stealth window adjustments and boss-key state.
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>>
      stealth_channel_;

  HWND child_hwnd_ = nullptr;
  WNDPROC original_child_wndproc_ = nullptr;

  std::optional<SavedWindowState> saved_window_state_;
  std::optional<DragBar> stealth_drag_bar_;
  bool stealth_enabled_ = false;
  bool stealth_adjusting_ = false;
  bool boss_hidden_ = false;
};

#endif  // RUNNER_FLUTTER_WINDOW_H_

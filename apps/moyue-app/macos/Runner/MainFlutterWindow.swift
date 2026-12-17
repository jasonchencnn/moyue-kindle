import AVFoundation
import Cocoa
import CoreServices
import FlutterMacOS

class MainFlutterWindow: NSWindow {
  private struct Appearance {
    let style: NSWindow.StyleMask
    let titleVisibility: NSWindow.TitleVisibility
    let titlebarTransparent: Bool
    let opaque: Bool
    let shadow: Bool
    let background: NSColor
    let flutterBackground: NSColor?
    let alpha: CGFloat
    let level: NSWindow.Level
    let frame: NSRect
    let minSize: NSSize
    let buttons: [(NSWindow.ButtonType, Bool)]
  }

  private struct DragBar {
    let left: CGFloat
    let top: CGFloat
    let right: CGFloat
    let height: CGFloat

    init?(_ arguments: Any?) {
      guard let values = arguments as? [String: Double],
            let left = values["left"], left.isFinite, left >= 0,
            let top = values["top"], top.isFinite, top >= 0,
            let right = values["right"], right.isFinite, right >= 0,
            let height = values["height"], height.isFinite, height > 0 else { return nil }
      self.left = left
      self.top = top
      self.right = right
      self.height = height
    }

    func contains(_ event: NSEvent, in view: NSView) -> Bool {
      let point = view.convert(event.locationInWindow, from: nil)
      let y = view.isFlipped ? point.y - view.bounds.minY : view.bounds.maxY - point.y
      return point.x >= view.bounds.minX + left && point.x < view.bounds.maxX - right
          && y >= top && y < top + height
    }
  }

  private var savedAppearance: Appearance?
  private var stealthDragBar: DragBar?
  private var stealthChannel: FlutterMethodChannel?
  private var bossHidden = false
  private var speech: MoyueSpeechChannel?

  override func awakeFromNib() {
    let flutterViewController = FlutterViewController()
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)

    RegisterGeneratedPlugins(registry: flutterViewController)

    super.awakeFromNib()

    let messenger = flutterViewController.engine.binaryMessenger
    speech = MoyueSpeechChannel(channel: FlutterMethodChannel(name: "moyue/tts", binaryMessenger: messenger))
    let channel = FlutterMethodChannel(name: "moyue/window_stealth", binaryMessenger: messenger)
    stealthChannel = channel
    channel.setMethodCallHandler { [weak self, weak flutterViewController] call, result in
      guard let self, let controller = flutterViewController else {
        result(FlutterError(code: "window_unavailable", message: nil, details: nil))
        return
      }
      switch call.method {
      case "setStealthMode":
        guard let args = call.arguments as? [String: Any],
              let enabled = args["enabled"] as? Bool,
              let adjusting = args["adjusting"] as? Bool,
              let alwaysOnTop = args["alwaysOnTop"] as? Bool else {
          result(FlutterError(code: "invalid_arguments", message: nil, details: nil))
          return
        }
        let bar = DragBar(args["dragBar"])
        if enabled && adjusting && bar == nil {
          result(FlutterError(code: "invalid_drag_bar", message: nil, details: nil))
          return
        }
        self.setStealth(enabled, dragBar: adjusting ? bar : nil,
                        alwaysOnTop: alwaysOnTop, controller: controller)
      case "resize":
        let size: NSSize
        switch call.arguments as? String {
        case "small": size = NSSize(width: 480, height: 380)
        case "medium": size = NSSize(width: 720, height: 560)
        case "wide": size = NSSize(width: 940, height: 330)
        default:
          result(FlutterError(code: "invalid_size", message: nil, details: nil))
          return
        }
        if self.stealthDragBar != nil && !self.styleMask.contains(.fullScreen) {
          self.resizeStealthWindow(to: size)
        }
      case "bossHide":
        if !self.bossHidden {
          self.bossHidden = true
          if self.styleMask.contains(.fullScreen) || !self.styleMask.contains(.miniaturizable) {
            NSApp.hide(nil)
          } else if !self.isMiniaturized {
            self.miniaturize(nil)
          }
        }
      case "bossRestore":
        self.restoreFromBoss()
      default:
        result(FlutterMethodNotImplemented)
        return
      }
      result(nil)
    }
    NotificationCenter.default.addObserver(
      self, selector: #selector(didRestoreFromDock),
      name: NSWindow.didDeminiaturizeNotification, object: self
    )

    NotificationCenter.default.addObserver(
      self, selector: #selector(didRestoreFromDock),
      name: NSApplication.didUnhideNotification, object: NSApp
    )

    FlutterMethodChannel(name: "moyue/library", binaryMessenger: messenger)
      .setMethodCallHandler { call, result in
        guard call.method == "openLibraryDirectory" else {
          result(FlutterMethodNotImplemented)
          return
        }
        guard let args = call.arguments as? [String: Any],
              let path = args["path"] as? String, path.hasPrefix("/") else {
          result(false)
          return
        }
        result(NSWorkspace.shared.open(URL(fileURLWithPath: path, isDirectory: true)))
      }

    FlutterMethodChannel(name: "moyue/dictionary", binaryMessenger: messenger)
      .setMethodCallHandler { call, result in
        guard call.method == "lookup", let word = call.arguments as? String else {
          result(FlutterMethodNotImplemented)
          return
        }
        let range = CFRange(location: 0, length: word.utf16.count)
        let definition = DCSCopyTextDefinition(nil, word as CFString, range)
        result(definition.map { $0.takeRetainedValue() as String })
      }
  }

  override func sendEvent(_ event: NSEvent) {
    if event.type == .leftMouseDown,
       !styleMask.contains(.fullScreen),
       let dragBar = stealthDragBar,
       let view = contentView,
       dragBar.contains(event, in: view) {
      // AppKit can consume the mouse-up. Keep the whole gesture native.
      performDrag(with: event)
      return
    }
    super.sendEvent(event)
  }

  private func resizeStealthWindow(to size: NSSize) {
    guard let visible = (screen ?? NSScreen.main)?.visibleFrame else { return }
    let width = min(size.width, visible.width)
    let height = min(size.height, visible.height)
    let x = min(max(frame.minX, visible.minX), visible.maxX - width)
    let y = min(max(frame.maxY - height, visible.minY), visible.maxY - height)
    setFrame(NSRect(x: x, y: y, width: width, height: height), display: true)
  }

  private func setStealth(_ enabled: Bool, dragBar: DragBar?,
                          alwaysOnTop: Bool, controller: FlutterViewController) {
    stealthDragBar = enabled ? dragBar : nil
    if !enabled {
      guard let original = savedAppearance else { return }
      applyTitlebar(original, stealth: false, adjusting: false)
      isOpaque = original.opaque
      hasShadow = original.shadow
      backgroundColor = original.background
      controller.backgroundColor = original.flutterBackground
      alphaValue = original.alpha
      level = original.level
      minSize = original.minSize
      if !styleMask.contains(.fullScreen) && frame != original.frame {
        setFrame(original.frame, display: true)
      }
      savedAppearance = nil
      invalidateShadow()
      return
    }

    if savedAppearance == nil {
      let buttons: [NSWindow.ButtonType] = [.closeButton, .miniaturizeButton, .zoomButton]
      savedAppearance = Appearance(
        style: styleMask, titleVisibility: titleVisibility,
        titlebarTransparent: titlebarAppearsTransparent, opaque: isOpaque,
        shadow: hasShadow, background: backgroundColor,
        flutterBackground: controller.backgroundColor, alpha: alphaValue, level: level,
        frame: frame, minSize: minSize,
        buttons: buttons.compactMap { type in
          standardWindowButton(type).map { (type, $0.isHidden) }
        }
      )
    }
    if let original = savedAppearance {
      applyTitlebar(original, stealth: true, adjusting: dragBar != nil)
      minSize = NSSize(width: 360, height: 260)
      level = alwaysOnTop ? .floating : original.level
    }
    isOpaque = false
    backgroundColor = .clear
    controller.backgroundColor = .clear
    hasShadow = false
    alphaValue = 1
    invalidateShadow()
  }

  private func applyTitlebar(_ original: Appearance, stealth: Bool, adjusting: Bool) {
    // Preserve AppKit's live fullscreen bit when toggled inside a Space.
    var target = stealth ? original.style.union(.fullSizeContentView) : original.style
    if stealth && !adjusting && !styleMask.contains(.fullScreen) {
      target.remove(.resizable)
    }
    target.remove(.fullScreen)
    if styleMask.contains(.fullScreen) { target.insert(.fullScreen) }
    if styleMask != target { styleMask = target }
    titleVisibility = stealth ? .hidden : original.titleVisibility
    titlebarAppearsTransparent = stealth || original.titlebarTransparent
    for (type, hidden) in original.buttons {
      standardWindowButton(type)?.isHidden = stealth || hidden
    }
  }

  private func restoreFromBoss() {
    if NSApp.isHidden { NSApp.unhide(nil) }
    if isMiniaturized { deminiaturize(nil) }
    makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
    didRestoreFromDock()
  }

  @objc private func didRestoreFromDock() {
    guard bossHidden, !isMiniaturized else { return }
    bossHidden = false
    stealthChannel?.invokeMethod("bossRestored", arguments: nil)
  }
}

@MainActor
final class MoyueSpeechChannel: NSObject, AVSpeechSynthesizerDelegate {
  // Retain the original object across queues for identity comparison only.
  private struct SpeechIdentity: @unchecked Sendable {
    let utterance: AVSpeechUtterance
  }

  private let channel: FlutterMethodChannel
  private let synthesizer = AVSpeechSynthesizer()
  private var current: (id: Int, utterance: AVSpeechUtterance)?

  init(channel: FlutterMethodChannel) {
    self.channel = channel
    super.init()
    synthesizer.delegate = self
    channel.setMethodCallHandler { [weak self] call, result in
      guard let self else {
        result(FlutterMethodNotImplemented)
        return
      }
      self.handle(call, result: result)
    }
  }

  private func handle(_ call: FlutterMethodCall, result: FlutterResult) {
    switch call.method {
    case "listVoices":
      let sorted = AVSpeechSynthesisVoice.speechVoices().sorted { a, b in
        (Self.languageRank(a.language), a.language, a.name, a.identifier)
          < (Self.languageRank(b.language), b.language, b.name, b.identifier)
      }
      result(sorted.map { ["id": $0.identifier, "name": $0.name, "locale": $0.language] })
    case "speak":
      guard let args = call.arguments as? [String: Any],
            let id = args["utteranceId"] as? Int,
            let text = args["text"] as? String,
            !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            let rate = args["rate"] as? Double, rate.isFinite else {
        result(FlutterError(code: "invalid_arguments", message: nil, details: nil))
        return
      }
      let utterance = AVSpeechUtterance(string: text)
      if let identifier = args["voiceId"] as? String {
        guard let voice = AVSpeechSynthesisVoice(identifier: identifier) else {
          channel.invokeMethod("onError", arguments: ["utteranceId": id])
          result(nil)
          return
        }
        utterance.voice = voice
      }
      utterance.rate = Self.nativeRate(rate)
      stop()
      current = (id, utterance)
      synthesizer.speak(utterance)
      result(nil)
    case "pause":
      _ = synthesizer.pauseSpeaking(at: .immediate)
      result(nil)
    case "resume":
      _ = synthesizer.continueSpeaking()
      result(nil)
    case "stop":
      stop()
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private static func languageRank(_ language: String) -> Int {
    switch language.split(separator: "-").first {
    case "zh": return 0
    case "en": return 1
    default: return 2
    }
  }

  nonisolated static func nativeRate(_ multiplier: Double) -> Float {
    let scaled = AVSpeechUtteranceDefaultSpeechRate * Float(min(max(multiplier, 0.5), 2.0))
    return min(max(scaled, AVSpeechUtteranceMinimumSpeechRate), AVSpeechUtteranceMaximumSpeechRate)
  }

  private func stop() {
    let id = current?.id
    current = nil
    _ = synthesizer.stopSpeaking(at: .immediate)
    if let id {
      channel.invokeMethod("onCancel", arguments: ["utteranceId": id])
    }
  }

  nonisolated private func emit(
    _ method: String, for utterance: AVSpeechUtterance, range: NSRange? = nil
  ) {
    let identity = SpeechIdentity(utterance: utterance)
    DispatchQueue.main.async { [weak self] in
      guard let self, let entry = self.current, entry.utterance === identity.utterance else { return }
      var arguments = ["utteranceId": entry.id]
      if let range {
        arguments["offset"] = range.location
        arguments["length"] = range.length
      } else {
        self.current = nil
      }
      self.channel.invokeMethod(method, arguments: arguments)
    }
  }

  nonisolated func speechSynthesizer(
    _ synthesizer: AVSpeechSynthesizer, willSpeakRangeOfSpeechString range: NSRange,
    utterance: AVSpeechUtterance
  ) {
    emit("onProgress", for: utterance, range: range)
  }

  nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
    emit("onFinish", for: utterance)
  }

  nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
    emit("onCancel", for: utterance)
  }
}

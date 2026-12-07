#!/usr/bin/env python3
"""Guard the early-input regression while the stock UI is still stopping."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / 'aristotle/crates/aristotle/src/main.rs').read_text()


class StartupTests(unittest.TestCase):
    def test_early_touch_does_not_disable_overlay_recovery(self):
        event_loop = SOURCE.split('fn run(&mut self, input: &mut Input)', 1)[1].split('self.watch_startup()?;', 1)[0]
        self.assertNotIn('self.startup_watch = None', event_loop)
        self.assertIn('self.render_ui()?', event_loop)
        watcher = SOURCE.split('fn watch_startup(&mut self)', 1)[1].split('fn poll_timeout', 1)[0]
        self.assertIn('Screen::Reader(_) | Screen::Opening', watcher)
        self.assertIn('Instant::now() >= watch.until', watcher)
        self.assertIn('self.repaint_screen(Refresh::Full)', watcher)


if __name__ == '__main__':
    unittest.main()

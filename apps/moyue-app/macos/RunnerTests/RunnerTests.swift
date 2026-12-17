import AVFoundation
import Testing
@testable import moyue_app

struct RunnerTests {
  @Test func speechRatesStayWithinSystemBounds() {
    let choices: [Double] = [0.5, 0.75, 1, 1.25, 1.5, 2]
    let rates = choices.map(MoyueSpeechChannel.nativeRate)
    #expect(rates == rates.sorted())
    #expect(rates.allSatisfy {
      (AVSpeechUtteranceMinimumSpeechRate...AVSpeechUtteranceMaximumSpeechRate).contains($0)
    })
    #expect(MoyueSpeechChannel.nativeRate(1) == AVSpeechUtteranceDefaultSpeechRate)
    #expect(MoyueSpeechChannel.nativeRate(0.1) == rates.first)
    #expect(MoyueSpeechChannel.nativeRate(4) == rates.last)
  }
}

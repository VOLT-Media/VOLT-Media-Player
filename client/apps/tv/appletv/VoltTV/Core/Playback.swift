import Foundation

/// A ceiling on the picture. It never promises the server anything this Apple TV can't play.
enum Quality: String, CaseIterable, Codable {
    case auto
    case uhd = "2160", fullHD = "1080", hd = "720", sd = "480"
    /// Not offered to people: the original file failed to play, so have the server convert it.
    case convert

    static let choices: [Quality] = [.auto, .uhd, .fullHD, .hd, .sd]

    var name: String {
        switch self {
        case .auto: return "Automatic"
        case .uhd: return "4K"
        case .fullHD: return "1080p"
        case .hd: return "720p"
        case .sd: return "480p"
        case .convert: return "Converted"
        }
    }

    func limit(_ profile: JSONValue) -> JSONValue {
        guard case .object(var fields) = profile else { return profile }
        let ceiling: (width: Int, height: Int, bitrate: Int)
        switch self {
        case .auto: return profile
        case .convert:
            fields["supportedDirectPlayContainers"] = .array([])
            return .object(fields)
        case .uhd: ceiling = (3840, 2160, 40_000_000)
        case .fullHD: ceiling = (1920, 1080, 10_000_000)
        case .hd: ceiling = (1280, 720, 4_000_000)
        case .sd: ceiling = (854, 480, 1_500_000)
        }
        for (name, value) in [("maxWidth", ceiling.width), ("maxHeight", ceiling.height), ("maxBitrateBps", ceiling.bitrate)] {
            if case .int(let current)? = fields[name] { fields[name] = .int(min(current, value)) } else { fields[name] = .int(value) }
        }
        return .object(fields)
    }
}

struct MediaSegment: Hashable {
    let type: String
    let startMs: Int
    let endMs: Int

    var skipLabel: String {
        switch type {
        case "Intro": return "Skip intro"
        case "Outro": return "Skip credits"
        case "Recap": return "Skip recap"
        case "Preview": return "Skip preview"
        case "Commercial": return "Skip ad"
        default: return "Skip"
        }
    }

    /// Files that name their chapters need no detection.
    static func from(_ chapters: [Playable.Chapter]) -> [MediaSegment] {
        let types = ["intro": "Intro", "opening": "Intro", "recap": "Recap", "credits": "Outro", "end credits": "Outro"]
        return chapters.compactMap { chapter in
            guard let name = chapter.title?.trimmingCharacters(in: .whitespaces).lowercased(), let type = types[name],
                  let end = chapter.endPositionMs else { return nil }
            return MediaSegment(type: type, startMs: chapter.startPositionMs, endMs: end)
        }
    }
}

extension VoltClient {
    func playable(_ ref: String) async throws -> Playable? {
        try await optionalField("playableForWatch", Queries.playable, ["playableRef": .string(ref)])
    }

    func decision(_ ref: String, profile: JSONValue) async throws -> PlaybackDecision {
        try await field("playbackDecisionForPlayable", Queries.decision,
                        ["input": .object(["playableRef": .string(ref), "playbackProfile": profile])])
    }

    func start(_ ref: String, profile: JSONValue, audio: Int?, subtitle: Int?, positionMs: Int) async throws -> PlaybackStart {
        try await field("startPlaybackForPlayable", Queries.startPlayback, ["input": .object([
            "playableRef": .string(ref), "playbackProfile": profile,
            "selectedAudioTrackIndex": .optional(audio), "selectedSubtitleTrackIndex": .optional(subtitle),
            "startPositionMs": .int(positionMs),
        ])])
    }

    /// False when the server has closed this stream, for example after a long pause.
    func report(session: String, positionMs: Int, paused: Bool) async throws -> Bool {
        struct Report: Decodable { let id: String; let activeLeaseId: String? }
        do {
            let report: Report = try await field("reportPlaybackProgress", Queries.reportProgress, ["input": .object([
                "playbackSessionId": .string(session), "positionMs": .int(positionMs), "isPaused": .bool(paused),
            ])])
            return report.activeLeaseId != nil
        } catch VoltError.server(let message, _) where message == "playback session has already ended" || message == "playback session not found" {
            return false
        }
    }

    func end(session: String, positionMs: Int) async {
        _ = try? await graphql(Queries.endPlayback, ["input": .object([
            "playbackSessionId": .string(session), "positionMs": .int(positionMs),
        ])], signedIn: true, as: [String: JSONValue].self)
    }

    /// Intros and credits the server found. The first request for a season only starts the search.
    func segments(_ itemId: String) async -> [MediaSegment] {
        struct Answer: Decodable {
            struct Item: Decodable {
                let type: String, start: Int, end: Int
                enum CodingKeys: String, CodingKey { case type = "Type", start = "StartTicks", end = "EndTicks" }
            }
            let Items: [Item]?
        }
        let path = "/MediaSegments/\(itemId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? itemId)?includeSegmentTypes=Intro,Outro,Recap,Preview,Commercial"
        guard let (data, response) = try? await file(path), response.statusCode == 200,
              let answer = try? JSONDecoder().decode(Answer.self, from: data) else { return [] }
        return (answer.Items ?? []).map { MediaSegment(type: $0.type, startMs: $0.start / 10_000, endMs: $0.end / 10_000) }
            .filter { $0.endMs > $0.startMs }
    }

    /// The server takes subtitles out of a file when first asked, which can take minutes for a big one.
    func subtitles(_ path: String) async throws -> [SubtitleCue] {
        let started = Date()
        var failures = 0, waits = 0
        while true {
            let answer = try? await file(path)
            try Task.checkCancellation()
            if let (data, response) = answer, response.statusCode == 200 { return SubtitleCue.parse(String(decoding: data, as: UTF8.self)) }
            if answer?.1.statusCode == 503, Date().timeIntervalSince(started) < 15 * 60 {
                waits += 1
                try await Task.sleep(nanoseconds: waits < 5 ? 1_000_000_000 : 3_000_000_000)
            } else {
                if let status = answer?.1.statusCode, status < 500 { throw VoltError.server(message: "Subtitles could not be loaded.", code: nil) }
                failures += 1
                if failures > 3 { throw VoltError.server(message: "Subtitles could not be loaded.", code: nil) }
                try await Task.sleep(nanoseconds: UInt64(failures * failures) * 1_000_000_000)
            }
        }
    }

    /// Waits until a stream has something to show. A native player gives up for good on an unfinished one.
    func waitForStream(_ path: String, limit: TimeInterval = 60) async throws {
        let deadline = Date().addingTimeInterval(limit)
        while true {
            try Task.checkCancellation()
            let answer = try? await file(path)
            if let (data, response) = answer {
                switch response.statusCode {
                case 200: return
                case 502:
                    let reason = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
                    throw VoltError.server(message: reason.map { String($0.prefix(300)) } ?? "The tuner could not open this channel. Try another one.", code: nil)
                case 401, 403: throw VoltError.signedOut
                case 404, 410: throw VoltError.server(message: "This stream has ended. Open it again.", code: nil)
                default: break
                }
            }
            if Date() >= deadline { throw VoltError.server(message: "The stream is taking too long to start. Try again.", code: nil) }
            try await Task.sleep(nanoseconds: 500_000_000)
        }
    }

    func loadPreferences() async throws -> PlayerPreferences {
        struct Saved: Decodable {
            struct Pair: Decodable { let key: String; let value: String }
            let customPrefs: [Pair]
        }
        let saved: Saved? = try await optionalField("displayPreferences", Queries.preferences,
                                                    ["id": .string(PlayerPreferences.id), "client": .string(PlayerPreferences.client)])
        return PlayerPreferences(Dictionary((saved?.customPrefs ?? []).map { ($0.key, $0.value) }, uniquingKeysWith: { _, new in new }))
    }

    /// Only what changed is sent, so choices this app doesn't know are left as they were.
    func savePreferences(_ change: [String: String]) async throws {
        _ = try await graphql(Queries.savePreferences, ["input": .object([
            "displayPreferencesId": .string(PlayerPreferences.id), "client": .string(PlayerPreferences.client),
            "customPrefs": .array(change.sorted { $0.key < $1.key }.map { .object(["key": .string($0.key), "value": .string($0.value)]) }),
        ])], signedIn: true, as: JSONValue.self)
    }
}

/// How one person likes to watch. The same choices as the web player, so every screen agrees.
struct PlayerPreferences: Equatable {
    static let id = "volt-player"
    static let client = "volt"

    enum Size: String, CaseIterable { case small, medium, large, huge
        var scale: Double { switch self { case .small: return 0.75; case .medium: return 1; case .large: return 1.35; case .huge: return 1.75 } }
        var name: String { self == .huge ? "Very large" : rawValue.capitalized }
    }
    enum Color: String, CaseIterable { case white, yellow, cyan }
    enum Background: String, CaseIterable { case outline, shade, solid }
    enum Position: String, CaseIterable { case bottom, raised, top }
    enum Mode: String, CaseIterable { case off, always, foreign
        var name: String { switch self { case .off: return "Off"; case .always: return "Always"; case .foreign: return "Foreign dialogue" } }
    }

    var size = Size.medium
    var color = Color.white
    var background = Background.outline
    var position = Position.bottom
    var mode = Mode.off
    var subtitleLanguage: String?
    var audioLanguage: String?
    var skipIntrosAlways = false
    /// Timing fixes made in the web player, by file and track. Positive shows subtitles later.
    var offsets: [String: Double] = [:]

    init() {}

    init(_ saved: [String: String]) { apply(saved) }

    /// Values this version doesn't know leave the choice as it was. An empty language means none.
    mutating func apply(_ saved: [String: String]) {
        size = saved["subtitleSize"].flatMap(Size.init) ?? size
        color = saved["subtitleColor"].flatMap(Color.init) ?? color
        background = saved["subtitleBackground"].flatMap(Background.init) ?? background
        position = saved["subtitlePosition"].flatMap(Position.init) ?? position
        mode = saved["subtitleMode"].flatMap(Mode.init) ?? mode
        if let language = saved["subtitleLanguage"] { subtitleLanguage = Language.key(language) == nil ? nil : language }
        if let language = saved["audioLanguage"] { audioLanguage = Language.key(language) == nil ? nil : language }
        if let skip = saved["skipIntros"] { skipIntrosAlways = skip == "always" }
        offsets = saved["subtitleOffsets"].flatMap { try? JSONDecoder().decode([String: Double].self, from: Data($0.utf8)) } ?? offsets
    }

    func offsetMs(source: String?, track: Int) -> Int { source.flatMap { offsets["\($0):\(track)"] }.map { Int($0) } ?? 0 }

    /// The tracks to ask for instead of the file's own. Nil keeps the server's audio, and no subtitles.
    /// Subtitles that would make the server convert the video are never turned on by themselves.
    func tracks(_ decision: PlaybackDecision) -> (audio: Int?, subtitle: Int?) {
        let standard = decision.audioTracks.first(where: \.isDefault) ?? decision.audioTracks.first
        let wanted = Language.key(audioLanguage)
        var chosen: AudioTrack?
        if let wanted, Language.key(standard?.language) != wanted {
            let matching = decision.audioTracks.filter { Language.key($0.language) == wanted }
            chosen = matching.first { !Self.isCommentary($0.title) } ?? matching.first
        }
        let playing = Language.key((chosen ?? standard)?.language)

        let showable = decision.subtitleTracks.filter { ["READY", "PENDING"].contains($0.status) && !$0.requiresTranscode }
        let wantedSubtitles = Language.key(subtitleLanguage)
        func full() -> SubtitleTrack? {
            let matching = showable.filter { !$0.isForced && (wantedSubtitles == nil || Language.key($0.language) == wantedSubtitles) }
            return matching.first { !$0.isSdh && !Self.isCommentary($0.title) } ?? matching.first
        }
        let subtitle: SubtitleTrack?
        switch mode {
        case .off: subtitle = nil
        case .always: subtitle = full()
        case .foreign:
            // Dialogue the viewer already understands only needs its foreign lines translated.
            if let understood = wanted ?? wantedSubtitles, let playing {
                subtitle = playing == understood ? showable.first { $0.isForced && Language.key($0.language) == playing } : full()
            } else { subtitle = nil }
        }
        return (chosen?.streamIndex, subtitle?.streamIndex)
    }

    private static func isCommentary(_ title: String?) -> Bool { title?.lowercased().contains("commentary") == true }
}

enum Language {
    private static let short = [
        "eng": "en", "fre": "fr", "fra": "fr", "ger": "de", "deu": "de", "spa": "es", "ita": "it", "jpn": "ja", "kor": "ko",
        "chi": "zh", "zho": "zh", "por": "pt", "rus": "ru", "dut": "nl", "nld": "nl", "swe": "sv", "nor": "no", "dan": "da",
        "fin": "fi", "pol": "pl", "tur": "tr", "ara": "ar", "hin": "hi", "heb": "he", "gre": "el", "ell": "el", "cze": "cs",
        "ces": "cs", "hun": "hu", "tha": "th", "vie": "vi", "ind": "id", "ukr": "uk", "rum": "ro", "ron": "ro", "bul": "bg",
        "hrv": "hr", "srp": "sr", "slo": "sk", "slk": "sk", "slv": "sl", "cat": "ca",
    ]
    static let offered = ["en", "es", "fr", "de", "it", "pt", "nl", "sv", "no", "da", "fi", "pl", "cs", "hu", "ro", "el", "tr",
                          "ru", "uk", "ar", "he", "hi", "zh", "ja", "ko", "vi", "th", "id"]

    /// "eng", "en" and "en-US" are one language.
    static func key(_ code: String?) -> String? {
        guard let primary = code?.trimmingCharacters(in: .whitespaces).lowercased().split(whereSeparator: { "-_".contains($0) }).first.map(String.init),
              (2...3).contains(primary.count), primary != "und", primary.allSatisfy({ $0.isASCII && $0.isLetter }) else { return nil }
        return short[primary] ?? primary
    }

    static func name(_ code: String?) -> String? {
        key(code).map { Locale.current.localizedString(forLanguageCode: $0) ?? $0.uppercased() }
    }
}

extension AudioTrack {
    func label(_ index: Int) -> String {
        let layout: String?
        switch channels ?? 0 {
        case 7...: layout = "7.1 surround"
        case 3...6: layout = "5.1 surround"
        case 2: layout = "Stereo"
        case 1: layout = "Mono"
        default: layout = nil
        }
        let language = Language.name(language)
        let extra = language != nil && title?.lowercased() != language?.lowercased() ? title : nil
        return [language ?? title ?? "Track \(index + 1)", extra, layout].compactMap { $0 }.joined(separator: " · ")
    }
}

extension SubtitleTrack {
    func label(_ index: Int) -> String {
        let language = Language.name(language)
        let extra = language != nil && title?.lowercased() != language?.lowercased() ? title : nil
        return [language ?? title ?? "Subtitles \(index + 1)", isForced ? "Foreign dialogue only" : nil,
                isSdh ? "For the deaf and hard of hearing" : nil, extra].compactMap { $0 }.joined(separator: " · ")
    }
}

/// One line of dialogue.
struct SubtitleCue: Equatable {
    struct Run: Equatable { var text: String; var italic = false; var bold = false; var underline = false }
    let startMs: Int
    let endMs: Int
    let atTop: Bool
    let lines: [[Run]]

    /// What is on screen at one moment. Overlapping dialogue stacks in spoken order.
    static func at(_ positionMs: Int, in cues: [SubtitleCue]) -> [SubtitleCue] {
        cues.filter { $0.startMs <= positionMs && positionMs < $0.endMs }
    }

    /// Reads WebVTT, and the SRT timings some files keep. Broken cues are skipped, not fatal.
    static func parse(_ source: String) -> [SubtitleCue] {
        let text = source.replacingOccurrences(of: "\u{FEFF}", with: "")
            .replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
        var cues: [SubtitleCue] = []
        for block in text.components(separatedBy: "\n\n") {
            let lines = block.components(separatedBy: "\n").drop { $0.trimmingCharacters(in: .whitespaces).isEmpty }.map { $0 }
            guard let index = lines.prefix(2).firstIndex(where: { $0.contains("-->") }) else { continue }
            let halves = lines[index].components(separatedBy: "-->")
            let after = halves[1].split(separator: " ", omittingEmptySubsequences: true).map(String.init)
            guard halves.count == 2, let start = time(halves[0]), let end = after.first.flatMap(time), end > start else { continue }
            let body = lines[(index + 1)...].joined(separator: "\n")
            let runs = parseText(body)
            guard !runs.isEmpty else { continue }
            cues.append(SubtitleCue(startMs: start, endMs: end, atTop: isAtTop(body, settings: Array(after.dropFirst())), lines: runs))
        }
        return cues.enumerated().sorted { ($0.element.startMs, $0.offset) < ($1.element.startMs, $1.offset) }.map(\.element)
    }

    private static func isAtTop(_ text: String, settings: [String]) -> Bool {
        if ["{\\an7}", "{\\an8}", "{\\an9}"].contains(where: text.contains) { return true }
        guard let line = settings.first(where: { $0.hasPrefix("line:") })?.dropFirst(5).split(separator: ",").first else { return false }
        if line.hasSuffix("%") { return Double(line.dropLast()).map { $0 < 40 } ?? false }
        return Double(line).map { $0 >= 0 && $0 < 5 } ?? false
    }

    private static func time(_ text: String) -> Int? {
        let parts = text.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: ",", with: ".").components(separatedBy: ":")
        guard (2...3).contains(parts.count), let seconds = Double(parts[parts.count - 1]) else { return nil }
        var minutes = 0
        for part in parts.dropLast() {
            guard let value = Int(part) else { return nil }
            minutes = minutes * 60 + value
        }
        return minutes * 60_000 + Int((seconds * 1000).rounded())
    }

    /// Keeps i, b and u. Every other tag, and leftover ASS override code, is dropped.
    private static func parseText(_ source: String) -> [[Run]] {
        var italic = 0, bold = 0, underline = 0
        let text = source.replacingOccurrences(of: #"\{\\[^}]*\}"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: "\\N", with: "\n")
        return text.components(separatedBy: "\n").compactMap { line in
            var runs: [Run] = []
            func add(_ part: Substring) {
                guard !part.isEmpty else { return }
                runs.append(Run(text: decode(String(part)), italic: italic > 0, bold: bold > 0, underline: underline > 0))
            }
            var rest = Substring(line)
            while let open = rest.firstIndex(of: "<"), let close = rest[open...].firstIndex(of: ">") {
                add(rest[..<open])
                var tag = rest[rest.index(after: open)..<close].lowercased()
                let step = tag.hasPrefix("/") ? -1 : 1
                if step < 0 { tag.removeFirst() }
                switch tag.prefix(while: \.isLetter) {
                case "i": italic = max(0, italic + step)
                case "b": bold = max(0, bold + step)
                case "u": underline = max(0, underline + step)
                default: break
                }
                rest = rest[rest.index(after: close)...]
            }
            add(rest)
            return runs.contains { !$0.text.trimmingCharacters(in: .whitespaces).isEmpty } ? runs : nil
        }
    }

    private static func decode(_ text: String) -> String {
        guard text.contains("&") else { return text }
        return [("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", "\u{A0}"), ("&lrm;", "\u{200E}"), ("&rlm;", "\u{200F}"),
                ("&quot;", "\""), ("&#39;", "'"), ("&apos;", "'"), ("&amp;", "&")]
            .reduce(text) { $0.replacingOccurrences(of: $1.0, with: $1.1) }
    }
}

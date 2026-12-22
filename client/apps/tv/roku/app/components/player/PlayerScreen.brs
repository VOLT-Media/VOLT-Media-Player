' What people see and press while something plays. stream.brs talks to the server.
'
' m.stage: "loading", "playing", "upNext" (the next episode starts by itself) or "failed".

sub init()
    look = Theme()
    Add(m.top, "Rectangle", { color: "#000000", width: 1920, height: 1080 })
    m.video = Add(m.top, "Video", { width: 1920, height: 1080, notificationInterval: 0.25, suppressCaptions: true, seekMode: "accurate", visible: false })
    m.video.trickPlayBar.filledBarBlendColor = look.main
    m.video.observeField("state", "OnState")
    m.video.observeField("position", "OnPosition")
    m.subtitles = Add(m.top, "SubtitleView")
    m.choices = m.global.preferences
    m.subtitles.choices = m.choices

    ' While the server gets something ready, or when it can't.
    m.cover = Add(m.top, "Group")
    Add(m.cover, "Rectangle", { color: look.page, width: 1920, height: 1080 })
    m.art = Add(m.cover, "Poster", { width: 1920, height: 1080, loadWidth: 1280, loadHeight: 720, loadDisplayMode: "scaleToZoom", opacity: 0.35 })
    m.name = AddText(m.cover, "title", "", look.left, 400, look.width, 2)
    m.words = AddText(m.cover, "body", "Getting it ready…", look.left, 520, 1300, 3)
    m.words.color = look.quiet
    m.coverActions = Add(m.cover, "ButtonRow", { translation: [look.left, 660], visible: false })
    m.coverActions.observeField("pressed", "OnCoverAction")

    m.note = Add(m.top, "Group", { translation: [look.left, 60], visible: false })
    AddPicture(m.note, "card.9", 0, 0, 760, 76, look.card)
    m.noteWords = AddText(m.note, "body", "", 32, 22, 700)
    m.skip = Add(m.top, "ButtonRow", { translation: [look.left, 780], visible: false })
    m.skip.observeField("pressed", "OnSkip")
    AddOptions()

    m.reporter = AddTimer(15, "Report", true)
    m.noteTimer = AddTimer(4, "HideNote")
    m.skipTimer = AddTimer(8, "LetGoOfSkip")
    m.countdown = AddTimer(1, "CountDown", true)
    m.top.observeField("details", "Begin")
    m.top.observeField("closing", "OnClosing")
    ' The languages people choose here carry on to the next episode, but aren't saved for good.
    m.quality = m.global.quality
    if CreateObject("roDeviceInfo").GetCaptionsMode() = "On" and m.choices.mode = "off" then m.choices.mode = "always"
    ShowLoading("")
end sub

sub ShowLoading(name as string)
    m.stage = "loading"
    m.countdown.control = "stop"
    if name <> "" then m.name.text = name
    m.words.text = "Getting it ready…"
    m.words.color = Theme().quiet
    m.coverActions.visible = false
    m.cover.visible = true
    CloseOptions()
    HideSkip()
    Focus(m.top)
end sub

sub ShowPlaying()
    m.stage = "playing"
    m.cover.visible = false
    m.video.visible = true
    if not m.options.visible then Focus(m.video)
end sub

sub ShowFailed(message as string)
    StopVideo()
    m.stage = "failed"
    m.countdown.control = "stop"
    m.words.text = message
    m.words.color = Theme().warning
    ShowCoverActions([{ id: "again", text: "Try again", look: "main" }, { id: "close", text: "Go back" }])
end sub

sub ShowCoverActions(buttons as object)
    CloseOptions()
    HideSkip()
    m.cover.visible = true
    m.coverActions.buttons = buttons
    m.coverActions.index = 0
    m.coverActions.visible = true
    Focus(m.coverActions)
end sub

sub OnCoverAction(event as object)
    if event.getData() = "close"
        GoBack()
    else if m.stage = "upNext"
        PlayVideo(m.nextRef, false)
    else
        m.recoveries = 0
        if m.playable = invalid then Begin() else StartStream(m.positionMs)
    end if
end sub

sub Say(text as string)
    m.noteWords.text = text
    m.note.visible = true
    m.noteTimer.control = "stop"
    m.noteTimer.control = "start"
end sub

sub HideNote()
    m.note.visible = false
end sub

' While playing ----------------------------------------------------------------------------

sub OnPosition()
    if not m.settled then return
    m.positionMs = m.originMs + Int(m.video.position * 1000)
    ShowSubtitlesNow()
    current = invalid
    for each segment in m.segments
        if m.positionMs >= segment.startMs and m.positionMs < segment.endMs - 1000 then current = segment
    end for
    if current = invalid
        HideSkip()
        return
    end if
    if current.kind = "Intro" and m.choices.skipIntros and current.skipped <> true
        SkipPast(current)
    else if m.segment = invalid or m.segment.startMs <> current.startMs
        m.segment = current
        m.skip.buttons = [{ id: "skip", text: SkipLabel(current.kind) }]
        m.skip.visible = true
        ' The button takes the remote for a moment. Any other key gives it back to the video.
        if Has(m.video) and m.video.state = "playing"
            Focus(m.skip)
            m.skipTimer.control = "start"
        end if
    end if
end sub

sub ShowSubtitlesNow()
    if m.cues = invalid
        m.subtitles.topText = ""
        m.subtitles.bottomText = ""
        return
    end if
    now = SubtitlesAt(m.cues, m.positionMs - m.cueOffsetMs)
    if now.top <> m.subtitles.topText then m.subtitles.topText = now.top
    if now.bottom <> m.subtitles.bottomText then m.subtitles.bottomText = now.bottom
end sub

sub OnSkip()
    if m.segment <> invalid then SkipPast(m.segment)
end sub

sub SkipPast(segment as object)
    segment.skipped = true
    m.video.seek = (segment.endMs - m.originMs) / 1000
    HideSkip()
end sub

sub HideSkip()
    m.segment = invalid
    if m.skip.visible
        LetGoOfSkip()
        m.skip.visible = false
    end if
end sub

sub LetGoOfSkip()
    m.skipTimer.control = "stop"
    if Has(m.skip) then Focus(m.video)
end sub

' The next episode -------------------------------------------------------------------------

function NextRef() as dynamic
    if m.playable = invalid then return invalid
    if m.playable.nextUpEntry <> invalid then return m.playable.nextUpEntry.playableRef
    return m.playable.nextPlayableRef
end function

sub ShowUpNext(video as object)
    m.stage = "upNext"
    m.nextRef = video.playableRef
    m.seconds = 10
    m.name.text = NameOf(video)
    ShowPicture(m.art, TextOr(video.backdropUrl, TextOr(video.posterUrl, "")))
    m.words.color = Theme().quiet
    ShowCoverActions([{ id: "now", text: "Play now", look: "main" }, { id: "close", text: "Stop here" }])
    ShowSeconds()
    m.countdown.control = "start"
end sub

sub ShowSeconds()
    m.words.text = "Up next in " + m.seconds.toStr() + " s"
end sub

sub CountDown()
    m.seconds = m.seconds - 1
    if m.seconds > 0
        ShowSeconds()
    else
        PlayVideo(m.nextRef, false)
    end if
end sub

' Keys ---------------------------------------------------------------------------------------

function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if m.options.visible then return OptionsKey(key)
    if m.stage <> "playing" then return false
    if key = "back"
        GoBack()
        return true
    else if key = "down"
        LetGoOfSkip()
        OpenOptions()
        return true
    else if Has(m.skip)
        LetGoOfSkip()
        if key = "play" then TogglePause()
        return true
    else if key = "up" and m.skip.visible
        Focus(m.skip)
        return true
    end if
    return false
end function

sub TogglePause()
    if m.video.state = "paused" then m.video.control = "resume" else m.video.control = "pause"
end sub

sub OnClosing()
    m.stage = "closed"
    for each timer in [m.reporter, m.noteTimer, m.skipTimer, m.countdown]
        timer.control = "stop"
    end for
    StopVideo()
    EndSession(m.positionMs)
end sub

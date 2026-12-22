' The panel with sound, subtitles, quality and the next episode. Down opens it.

sub AddOptions()
    look = Theme()
    m.options = Add(m.top, "Group", { translation: [1080, 60], visible: false })
    AddPicture(m.options, "card.9", 0, 0, 780, 960, look.card)
    AddPicture(m.options, "card-line.9", 0, 0, 780, 960, look.line)
    m.optionsTitle = AddText(m.options, "heading", "", 48, 44, 680)
    m.optionsList = Add(m.options, "ButtonRow", { translation: [48, 120], vertical: true, room: 792 })
    m.optionsList.observeField("pressed", "OnOption")
end sub

sub OpenOptions()
    if m.audioTracks = invalid then return
    ShowOptions("")
    m.options.visible = true
    Focus(m.optionsList)
end sub

sub CloseOptions()
    if not m.options.visible then return
    m.options.visible = false
    if m.stage = "playing" then Focus(m.video)
end sub

function OptionsKey(key as string) as boolean
    if key = "back" or key = "left"
        if m.optionsPage = "" then CloseOptions() else ShowOptions("")
        return true
    end if
    ' The video must not react to keys while the panel is open.
    if key = "play" then TogglePause()
    return true
end function

function Shortened(text as string) as string
    if Len(text) > 38 then return Left(text, 37) + "…"
    return text
end function

sub ShowOptions(page as string)
    m.optionsPage = page
    buttons = []
    at = 0
    if page = ""
        m.optionsTitle.text = "Playing options"
        sound = "Standard"
        for index = 0 to m.audioTracks.count() - 1
            if m.audioTracks[index].streamIndex = m.audio then sound = AudioLabel(m.audioTracks[index], index)
        end for
        words = "Off"
        for index = 0 to m.subtitleTracks.count() - 1
            if m.subtitleTracks[index].streamIndex = m.subtitle then words = SubtitleLabel(m.subtitleTracks[index], index)
        end for
        if m.audioTracks.count() > 1 then buttons.push({ id: "page:sound", text: "Sound: " + sound })
        if m.subtitleTracks.count() > 0 then buttons.push({ id: "page:subtitles", text: "Subtitles: " + words })
        buttons.push({ id: "page:quality", text: "Quality: " + QualityName(m.quality) })
        buttons.push({ id: "restart", text: "Start over" })
        if NextRef() <> invalid then buttons.push({ id: "next", text: "Next episode" })
    else if page = "sound"
        m.optionsTitle.text = "Sound"
        for index = 0 to m.audioTracks.count() - 1
            track = m.audioTracks[index]
            buttons.push({ id: "sound:" + track.streamIndex.toStr(), text: AudioLabel(track, index), chosen: track.streamIndex = m.audio })
        end for
    else if page = "subtitles"
        m.optionsTitle.text = "Subtitles"
        buttons.push({ id: "subtitles:off", text: "Off", chosen: m.subtitle = invalid })
        for index = 0 to m.subtitleTracks.count() - 1
            track = m.subtitleTracks[index]
            buttons.push({ id: "subtitles:" + track.streamIndex.toStr(), text: SubtitleLabel(track, index), chosen: track.streamIndex = m.subtitle })
        end for
    else
        m.optionsTitle.text = "Highest picture quality"
        for each choice in QualityChoices()
            buttons.push({ id: "quality:" + choice.id, text: choice.text, chosen: choice.id = m.quality })
        end for
    end if
    for index = 0 to buttons.count() - 1
        buttons[index].text = Shortened(buttons[index].text)
        if buttons[index].chosen = true then at = index
    end for
    m.optionsList.buttons = buttons
    m.optionsList.index = at
end sub

sub OnOption(event as object)
    parts = event.getData().split(":")
    if parts[0] = "page"
        ShowOptions(parts[1])
        return
    end if
    CloseOptions()
    if parts[0] = "sound"
        ChooseSound(parts[1].toInt())
    else if parts[0] = "subtitles"
        ChooseSubtitles(parts[1])
    else if parts[0] = "quality"
        m.top.getScene().callFunc("ChooseQuality", parts[1])
        if m.quality <> parts[1]
            m.quality = parts[1]
            StartStream(m.positionMs)
        end if
    else if parts[0] = "restart"
        ' A stream can start later than the film does.
        if m.originMs > 0 then StartStream(0) else m.video.seek = 0
    else
        ' Going on during the credits means this one was watched.
        if m.segment <> invalid and m.segment.kind = "Outro" and m.playable.runtimeMs <> invalid then m.positionMs = m.playable.runtimeMs
        PlayVideo(NextRef(), false)
    end if
end sub

sub ChooseSound(index as integer)
    if index = m.audio then return
    m.audio = index
    for each track in m.audioTracks
        if track.streamIndex = index then m.choices.audioLanguage = LanguageKey(track.language)
    end for
    StartStream(m.positionMs)
end sub

sub ChooseSubtitles(choice as string)
    before = SubtitleOn()
    m.subtitle = invalid
    m.choices.mode = "off"
    if choice <> "off"
        m.subtitle = choice.toInt()
        m.choices.mode = "always"
    end if
    track = SubtitleOn()
    if track <> invalid and LanguageKey(track.language) <> invalid then m.choices.subtitleLanguage = LanguageKey(track.language)
    ClearSubtitles()
    ' Pictures are part of the video, so putting those in or taking them out needs a new stream.
    if (before <> invalid and before.requiresTranscode) or (track <> invalid and track.requiresTranscode)
        StartStream(m.positionMs)
    else if track <> invalid
        LoadSubtitles(track)
    end if
end sub

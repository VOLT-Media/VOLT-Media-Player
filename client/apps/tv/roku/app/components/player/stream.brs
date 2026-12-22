' Gets a video from the server and keeps the server up to date about it.
'
' m.playable   the video, m.session what the server opened for it
' m.positionMs where people are, on the film's own clock. m.originMs is where the stream's clock starts.
' m.settled    false until playback has reached the place it should start. Positions before that mean nothing.

sub Begin()
    details = m.top.details
    m.settled = false
    m.positionMs = 0
    m.originMs = 0
    m.recoveries = 0
    m.segments = []
    if HasText(details.playableRef)
        PlayVideo(details.playableRef, details.resume = true)
    else
        m.asked = AskGraph("Title", { "librarySlug": details.librarySlug, "titleSlug": details.titleSlug }, "OnTitle")
    end if
end sub

' The answer to the newest question, or invalid when it's another one, or when it's a problem.
function Expected(event as object) as object
    if m.stage = "closed" or not IsAnswerTo(event, m.asked) then return invalid
    m.asked = invalid
    answer = event.getData()
    if answer.ok then return answer.data
    ShowFailed(answer.message)
    return invalid
end function

' A title that nobody has started: its own video, or the first episode of its first season.
sub OnTitle(event as object)
    data = Expected(event)
    if data = invalid then return
    title = data.playerTitle
    if title <> invalid
        target = PlayTarget(title)
        if target <> invalid
            PlayVideo(target.playableRef, target.resume)
            return
        end if
        seasons = OrderedSeasons(title.seasons)
        if seasons.count() > 0
            m.asked = AskGraph("Season", { "librarySlug": m.top.details.librarySlug, "titleSlug": title.titleSlug, "seasonSlug": seasons[0].seasonSlug }, "OnFirstSeason")
            return
        end if
    end if
    ShowFailed("There’s no video for this title on the server.")
end sub

sub OnFirstSeason(event as object)
    data = Expected(event)
    if data = invalid then return
    if data.playerSeason <> invalid
        for each episode in data.playerSeason.episodes
            if episode.playableRef <> invalid
                PlayVideo(episode.playableRef, IsResumable(episode))
                return
            end if
        end for
    end if
    ShowFailed("There’s no video for this title on the server.")
end sub

sub PlayVideo(playableRef as string, resume as boolean)
    StopVideo()
    EndSession(m.positionMs)
    ShowLoading("")
    m.playable = invalid
    m.resume = resume
    m.recoveries = 0
    m.segments = []
    ClearSubtitles()
    if m.quality = "convert" then m.quality = m.global.quality
    m.asked = AskGraph("Playable", { "playableRef": playableRef }, "OnPlayable")
end sub

sub OnPlayable(event as object)
    data = Expected(event)
    if data = invalid then return
    m.playable = data.playableForWatch
    if m.playable = invalid
        ShowFailed("This video isn’t on the server any more.")
        return
    end if
    m.name.text = NameOf(m.playable)
    ShowPicture(m.art, TextOr(m.playable.backdropUrl, TextOr(m.playable.posterUrl, "")))
    m.positionMs = 0
    if m.resume and IsResumable(m.playable) then m.positionMs = m.playable.bookmark.positionMs
    m.segments = ChapterSegments(m.playable.chapters)
    ' The first request for a season only starts the search for its intros.
    if m.segments.count() = 0 then m.askedSegments = Ask("text", { path: "/MediaSegments/" + m.playable.itemId + "?includeSegmentTypes=Intro,Outro,Recap,Preview,Commercial" }, "OnSegments")
    m.asked = AskGraph("PlaybackDecision", { "input": { "playableRef": m.playable.playableRef, "playbackProfile": PlaybackProfile(m.quality) } }, "OnDecision")
end sub

' A film's title, or a show's title with the episode's.
function NameOf(video as object) as string
    if video.displayTitle = video.title then return video.title
    return JoinText([video.title, video.displayTitle], "  ·  ")
end function

sub OnSegments(event as object)
    if IsAnswerTo(event, m.askedSegments) and event.getData().ok then m.segments = ServerSegments(event.getData().text)
end sub

sub OnDecision(event as object)
    data = Expected(event)
    if data = invalid then return
    decision = data.playbackDecisionForPlayable
    wanted = ChooseTracks(decision.audioTracks, decision.subtitleTracks, m.choices)
    m.audio = wanted.audio
    m.subtitle = wanted.subtitle
    m.subtitleTracks = decision.subtitleTracks
    StartStream(m.positionMs)
end sub

' The subtitle track that is on, or invalid.
function SubtitleOn() as object
    if m.subtitle = invalid or m.subtitleTracks = invalid then return invalid
    for each track in m.subtitleTracks
        if track.streamIndex = m.subtitle then return track
    end for
    return invalid
end function

sub StartStream(positionMs as integer)
    StopVideo()
    EndSession(positionMs)
    ShowLoading("")
    m.positionMs = positionMs
    ' Subtitles that are pictures have to be drawn into the video by the server.
    drawn = invalid
    track = SubtitleOn()
    if track <> invalid and track.requiresTranscode then drawn = track.streamIndex
    m.asked = AskGraph("StartPlayback", { "input": {
        "playableRef": m.playable.playableRef, "playbackProfile": PlaybackProfile(m.quality),
        "selectedAudioTrackIndex": m.audio, "selectedSubtitleTrackIndex": drawn, "startPositionMs": positionMs
    } }, "OnStarted")
end sub

sub OnStarted(event as object)
    data = Expected(event)
    if data = invalid then return
    started = data.startPlaybackForPlayable
    m.session = started.session
    m.audioTracks = started.audioTracks
    m.subtitleTracks = started.subtitleTracks
    if m.session.selectedAudioTrackIndex <> invalid then m.audio = m.session.selectedAudioTrackIndex
    track = SubtitleOn()
    if track = invalid
        m.subtitle = invalid
        ClearSubtitles()
    else if track.requiresTranscode
        ClearSubtitles()
    else if m.cues = invalid
        LoadSubtitles(track)
    end if
    delivery = started.delivery
    m.isDirect = HasText(delivery.fileUrl)
    m.originMs = 0
    if m.isDirect
        m.path = delivery.fileUrl
        m.asked = Ask("type", { path: m.path }, "OnReady")
    else if HasText(delivery.masterManifestUrl)
        if started.lease.mediaTimeOriginMs <> invalid then m.originMs = started.lease.mediaTimeOriginMs
        ' VOLT draws subtitles itself, so the stream needn't list them.
        m.path = delivery.masterManifestUrl + "?subtitles=off"
        ' Roku gives up on a playlist that isn't there yet, so wait for it here.
        m.asked = Ask("text", { path: m.path, patience: 60 }, "OnReady")
    else
        ShowFailed("The server had nothing to play.")
    end if
end sub

sub OnReady(event as object)
    if m.stage = "closed" or not IsAnswerTo(event, m.asked) then return
    m.asked = invalid
    answer = event.getData()
    if not answer.ok
        ShowFailed(answer.message)
        return
    end if
    content = CreateObject("roSGNode", "ContentNode")
    content.title = m.playable.title
    content.secondaryTitle = TextOr(m.playable.subtitle, "")
    if m.playable.displayTitle <> m.playable.title then content.secondaryTitle = JoinText([m.playable.subtitle, m.playable.displayTitle], "  ·  ")
    content.streamFormat = "hls"
    if m.isDirect
        content.streamFormat = "mp4"
        if CreateObject("roRegex", "matroska|webm", "i").isMatch(answer.text) then content.streamFormat = "mkv"
    end if
    server = m.global.server
    content.url = FullAddress(m.path, server.origin)
    if IsOnServer(content.url, server.origin) then content.HttpHeaders = ["X-Volt-Client:" + server.clientToken]
    if Left(content.url, 8) = "https://" then content.HttpCertificatesFile = "common:/certs/ca-bundle.crt"
    m.startSeconds = (m.positionMs - m.originMs) / 1000
    if m.startSeconds < 1 then m.startSeconds = 0
    content.playStart = m.startSeconds
    m.settled = false
    m.playing = true
    m.video.content = content
    m.video.visible = true
    m.video.control = "play"
end sub

sub OnState()
    state = m.video.state
    if m.playing <> true or m.stage = "closed" then return
    if state = "playing"
        if not m.settled
            m.settled = true
            m.reporter.control = "start"
            ShowPlaying()
        end if
        Report()
    else if state = "paused"
        Report()
    else if state = "finished"
        Finished()
    else if state = "error"
        Broke()
    end if
end sub

sub StopVideo()
    m.playing = false
    m.settled = false
    m.reporter.control = "stop"
    if m.video.content <> invalid
        m.video.control = "stop"
        m.video.content = invalid
    end if
    m.video.visible = false
    ' A stream that only opens now is ended again by the server task.
    if m.asked <> invalid then m.asked.abandoned = true
    m.asked = invalid
end sub

sub EndSession(positionMs as integer)
    if m.session = invalid then return
    AskGraph("EndPlayback", { "input": { "playbackSessionId": m.session.id, "positionMs": positionMs } }, "OnEnded")
    m.session = invalid
end sub

sub OnEnded()
    ' Nothing to do. The screens behind hear about it from the server task.
end sub

sub Finished()
    runtime = m.positionMs
    if m.playable.runtimeMs <> invalid then runtime = m.playable.runtimeMs
    ' A stream that stops well before the end broke off. It did not finish.
    if m.positionMs < runtime - 15000
        Broke()
        return
    end if
    if runtime > m.positionMs then m.positionMs = runtime
    StopVideo()
    EndSession(m.positionMs)
    ClearSubtitles()
    following = NextRef()
    if following = invalid
        GoBack()
        return
    end if
    ShowLoading("")
    m.asked = AskGraph("Playable", { "playableRef": following }, "OnFollowing")
end sub

sub OnFollowing(event as object)
    if m.stage = "closed" or not IsAnswerTo(event, m.asked) then return
    m.asked = invalid
    answer = event.getData()
    if answer.ok and answer.data.playableForWatch <> invalid then ShowUpNext(answer.data.playableForWatch) else GoBack()
end sub

' Playback broke off. Try again in a way that is likelier to work before giving up.
sub Broke()
    m.recoveries = m.recoveries + 1
    if m.recoveries > 2
        EndSession(m.positionMs)
        message = "This video stopped working. Check your server, then try again."
        if HasText(m.video.errorMsg) then message = message + Chr(10) + "Roku says: " + m.video.errorMsg
        ShowFailed(message)
        return
    end if
    ' The file itself wouldn't play, so have the server convert it.
    if m.isDirect then m.quality = "convert"
    StartStream(m.positionMs)
end sub

sub Report()
    if not m.settled or m.session = invalid then return
    m.report = AskGraph("ReportProgress", { "input": { "playbackSessionId": m.session.id, "positionMs": m.positionMs, "isPaused": m.video.state = "paused" } }, "OnReported")
end sub

sub OnReported(event as object)
    if m.stage = "closed" or m.session = invalid or not IsAnswerTo(event, m.report) then return
    answer = event.getData()
    ended = false
    if answer.ok
        ended = answer.data.reportPlaybackProgress.activeLeaseId = invalid
    else if answer.kind = "stopped"
        m.session = invalid
        ShowFailed(answer.message)
    else
        ended = answer.message = "playback session has already ended" or answer.message = "playback session not found"
    end if
    ' The server closed the stream, for example during a long pause. Carry on from the same place.
    if ended and m.video.state <> "paused"
        m.session = invalid
        StartStream(m.positionMs)
    end if
end sub

' Subtitles ------------------------------------------------------------------------------------

sub ClearSubtitles()
    m.cues = invalid
    m.cueOffsetMs = 0
    m.askedSubtitles = invalid
    m.subtitles.topText = ""
    m.subtitles.bottomText = ""
end sub

sub LoadSubtitles(track as object)
    ClearSubtitles()
    offset = m.choices.offsets[m.session.mediaSourceId + ":" + track.streamIndex.toStr()]
    if offset <> invalid then m.cueOffsetMs = offset
    if not HasText(track.deliveryUrl)
        Say("These subtitles aren’t ready yet.")
        return
    end if
    if track.status <> "READY" then Say("Getting subtitles ready…")
    ' Taking subtitles out of a big file can take the server minutes.
    m.askedSubtitles = Ask("text", { path: track.deliveryUrl, patience: 900 }, "OnSubtitles")
end sub

sub OnSubtitles(event as object)
    if m.stage = "closed" or not IsAnswerTo(event, m.askedSubtitles) then return
    if event.getData().ok
        HideNote()
        m.cues = ReadSubtitles(event.getData().text)
        ShowSubtitlesNow()
    else
        m.subtitle = invalid
        Say("Subtitles could not be loaded.")
    end if
end sub

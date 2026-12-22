sub init()
    look = Theme()
    AddBackdrop()
    m.body = Add(m.top, "Group", { visible: false })
    m.name = AddText(m.body, "title", "", look.left, 110, 1200, 2)
    m.info = Add(m.body, "Group", { translation: [0, 0] })
    m.facts = AddText(m.info, "body", "", look.left, 180, 1300)
    m.facts.color = look.quiet
    m.summary = AddText(m.info, "body", "", look.left, 230, 1100, 5)
    m.actions = Add(m.body, "ButtonRow", { translation: [look.left, 470] })
    m.problem = AddText(m.body, "body", "", look.left, 556, look.width)
    m.problem.color = look.warning
    m.seasons = Add(m.body, "ButtonRow", { translation: [look.left, 610] })
    m.episodes = Add(m.body, "RowList", {
        itemComponentName: "Card", translation: [look.left - 10, 706], itemSize: [1824, 305], numRows: 1, rowItemSize: [[420, 305]],
        rowItemSpacing: [[12, 0]], drawFocusFeedback: false, rowFocusAnimationStyle: "floatingFocus", visible: false
    })
    m.actions.observeField("pressed", "OnAction")
    m.seasons.observeField("pressed", "OnSeason")
    m.episodes.observeField("rowItemFocused", "OnEpisode")
    m.episodes.observeField("rowItemSelected", "OnEpisodeSelected")
    m.top.observeField("details", "Load")
    m.global.server.observeField("changes", "Load")
    m.season = ""
    m.waiting = AddText(m.top, "body", "", look.left, 480, look.width, 2)
end sub

sub Load()
    details = m.top.details
    if details = invalid then return
    m.asked = AskGraph("Title", { "librarySlug": details.librarySlug, "titleSlug": details.titleSlug }, "OnTitle")
end sub

sub OnTitle(event as object)
    if not IsAnswerTo(event, m.asked) then return
    answer = event.getData()
    if answer.ok and answer.data.playerTitle = invalid then answer = { ok: false, message: "This title isn’t on the server any more." }
    if not answer.ok
        if not m.body.visible then m.waiting.text = answer.message
        return
    end if
    m.waiting.text = ""
    m.item = answer.data.playerTitle
    m.item.librarySlug = m.top.details.librarySlug
    m.ordered = OrderedSeasons(m.item.seasons)
    m.isShow = m.ordered.count() > 0 or m.item.playableRef = invalid
    m.name.text = m.item.title
    ' A name of two lines pushes the rest down.
    extra = 0
    if m.name.boundingRect().height > 80 then extra = 54
    m.info.translation = [0, extra]
    if m.isShow then m.body.translation = [0, 0] else m.body.translation = [0, 240]
    ShowBackdrop(m.item.backdropUrl)
    ShowInfo(FactsAbout(m.item), m.item.summary)
    ShowActions()
    m.body.visible = true
    if m.isShow then ShowSeasons()
    if m.focused = invalid then Focus(m.actions)
end sub

sub ShowInfo(facts as string, summary as dynamic)
    m.facts.text = facts
    m.summary.text = TextOr(summary, "")
end sub

function FactsAbout(item as object) as string
    about = item.metadata
    if type(about) <> "roAssociativeArray" then about = {}
    facts = []
    if about.year <> invalid then facts.push(about.year.toStr()) else if not m.isShow then facts.push(item.subtitle)
    facts.push(about.officialRating)
    if m.isShow
        count = 0
        for each season in m.ordered
            if season.seasonNumber > 0 then count = count + 1
        end for
        if count = 1 then facts.push("1 season") else if count > 1 then facts.push(count.toStr() + " seasons")
    else
        facts.push(DurationText(item.runtimeMs))
    end if
    if about.combinedRating <> invalid then facts.push("★ " + (Int(about.combinedRating * 10 + 0.5) / 10).toStr())
    if type(about.genres) = "roArray"
        genres = []
        for each genre in about.genres
            if genres.count() < 3 then genres.push(genre)
        end for
        facts.push(JoinText(genres, ", "))
    end if
    if type(item.mediaFeatures) = "roArray" then facts.push(JoinText(item.mediaFeatures, "  ·  "))
    return JoinText(facts, "  ·  ")
end function

sub ShowActions()
    target = PlayTarget(m.item)
    resumes = target <> invalid and target.resume
    label = "Play"
    if resumes
        label = "Resume"
        if m.isShow and m.item.resumeEntry <> invalid and HasText(m.item.resumeEntry.subtitle) then label = "Resume " + m.item.resumeEntry.subtitle
    else if m.isShow and m.item.nextUpEntry <> invalid
        label = "Play " + TextOr(m.item.nextUpEntry.subtitle, "next episode")
    end if
    buttons = [{ id: "play", text: label, look: "main" }]
    if resumes then buttons.push({ id: "again", text: "Start over" })
    data = m.item.userData
    if data <> invalid
        if data.isFavorite then buttons.push({ id: "favorite", text: "Remove from My List" }) else buttons.push({ id: "favorite", text: "Add to My List" })
        if data.played then buttons.push({ id: "played", text: "Mark as unwatched" }) else buttons.push({ id: "played", text: "Mark as watched" })
    end if
    m.actions.buttons = buttons
end sub

sub OnAction(event as object)
    action = event.getData()
    target = PlayTarget(m.item)
    m.problem.text = ""
    if action = "play"
        if target = invalid then target = { librarySlug: m.item.librarySlug, titleSlug: m.item.titleSlug }
        OpenScreen("PlayerScreen", target)
    else if action = "again"
        OpenScreen("PlayerScreen", { playableRef: target.playableRef, resume: false })
    else if action = "favorite"
        AskGraph("SetFavorite", { "input": { "itemRef": m.item.userData.itemRef, "isFavorite": not m.item.userData.isFavorite } }, "OnMarked")
    else
        AskGraph("SetPlayed", { "input": { "itemRef": m.item.userData.itemRef, "played": not m.item.userData.played } }, "OnMarked")
    end if
end sub

sub OnMarked(event as object)
    if not event.getData().ok then m.problem.text = event.getData().message
end sub

' Seasons and episodes ---------------------------------------------------------------------

' The season people are in the middle of comes first.
sub ShowSeasons()
    if m.season = "" and m.ordered.count() > 0
        m.season = m.ordered[0].seasonSlug
        entry = m.item.resumeEntry
        if entry = invalid then entry = m.item.nextUpEntry
        if entry <> invalid and HasText(entry.subtitle)
            number = CreateObject("roRegex", "S(\d+)", "").match(entry.subtitle)
            for each season in m.ordered
                if number.count() > 1 and season.seasonNumber = number[1].toInt() then m.season = season.seasonSlug
            end for
        end if
    end if
    ShowSeasonNames()
    LoadSeason()
end sub

sub ShowSeasonNames()
    buttons = []
    for each season in m.ordered
        buttons.push({ id: season.seasonSlug, text: SeasonName(season), look: "tab", chosen: season.seasonSlug = m.season })
    end for
    m.seasons.buttons = buttons
end sub

sub OnSeason(event as object)
    if m.season = event.getData() then return
    m.season = event.getData()
    m.episodes.visible = false
    ShowSeasonNames()
    LoadSeason()
end sub

sub LoadSeason()
    if m.season = "" then return
    m.askedSeason = AskGraph("Season", { "librarySlug": m.item.librarySlug, "titleSlug": m.item.titleSlug, "seasonSlug": m.season }, "OnSeasonLoaded")
end sub

sub OnSeasonLoaded(event as object)
    if not IsAnswerTo(event, m.askedSeason) then return
    answer = event.getData()
    if not answer.ok or answer.data.playerSeason = invalid
        if not answer.ok then m.problem.text = answer.message
        return
    end if
    content = CreateObject("roSGNode", "ContentNode")
    row = content.createChild("ContentNode")
    nextEpisode = 0
    entry = m.item.resumeEntry
    if entry = invalid then entry = m.item.nextUpEntry
    for each episode in answer.data.playerSeason.episodes
        card = EpisodeCard(episode)
        if card.picture = "" then card.picture = TextOr(m.item.backdropUrl, "")
        if entry <> invalid and episode.playableRef = entry.playableRef then nextEpisode = row.getChildCount()
        row.appendChild(card)
    end for
    if row.getChildCount() = 0 then return
    ' Coming back from an episode, stay on it. Otherwise start at the one to watch next.
    if Has(m.episodes) or m.episodes.visible then nextEpisode = m.episodes.rowItemFocused[1]
    m.episodes.content = content
    if nextEpisode < row.getChildCount() then m.episodes.jumpToRowItem = [0, nextEpisode]
    m.episodes.visible = true
end sub

function FocusedEpisode() as object
    place = m.episodes.rowItemFocused
    if m.episodes.content = invalid or place = invalid or place.count() < 2 then return invalid
    return m.episodes.content.getChild(0).getChild(place[1])
end function

sub OnEpisode()
    card = FocusedEpisode()
    if card <> invalid and Has(m.episodes) then ShowInfo(JoinText([card.name, card.detail], "  ·  "), card.item.summary)
end sub

sub OnEpisodeSelected()
    card = FocusedEpisode()
    if card <> invalid and card.item.playableRef <> invalid then OpenScreen("PlayerScreen", { playableRef: card.item.playableRef, resume: IsResumable(card.item) })
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press or not m.body.visible then return false
    if key = "down"
        if Has(m.actions) and m.isShow and m.ordered.count() > 1
            Focus(m.seasons)
            return true
        else if (Has(m.actions) or Has(m.seasons)) and m.episodes.visible
            Focus(m.episodes)
            OnEpisode()
            return true
        end if
    else if key = "up" and not Has(m.actions)
        if Has(m.episodes) then ShowInfo(FactsAbout(m.item), m.item.summary)
        if Has(m.episodes) and m.ordered.count() > 1 then Focus(m.seasons) else Focus(m.actions)
        return true
    else if key = "play"
        if Has(m.episodes)
            OnEpisodeSelected()
        else
            target = PlayTarget(m.item)
            if target = invalid then target = { librarySlug: m.item.librarySlug, titleSlug: m.item.titleSlug }
            OpenScreen("PlayerScreen", target)
        end if
        return true
    else if key = "options" and Has(m.episodes)
        card = FocusedEpisode()
        AskGraph("SetPlayed", { "input": { "itemRef": card.item.userData.itemRef, "played": not card.watched } }, "OnMarked")
        return true
    end if
    return false
end function

' Turns the server's answers into cards for the lists.

function NewCard(shape as string, item as object) as object
    card = CreateObject("roSGNode", "CardContent")
    card.shape = shape
    card.item = item
    return card
end function

' A movie or a show.
function TitleCard(item as object, librarySlug as string) as object
    item["librarySlug"] = librarySlug
    card = NewCard("poster", item)
    card.name = item.title
    card.detail = TextOr(item.subtitle, "")
    card.picture = TextOr(item.posterUrl, "")
    card.watched = IsWatched(item)
    entry = item.resumeEntry
    if entry <> invalid then card.progress = Fraction(entry.positionMs, entry.runtimeMs) else card.progress = BookmarkFraction(item)
    return card
end function

' Something half watched, or the next episode of a show.
function EntryCard(entry as object) as object
    card = NewCard("wide", entry)
    left = ""
    if entry.positionMs <> invalid and entry.runtimeMs <> invalid then left = DurationText(entry.runtimeMs - entry.positionMs)
    if left <> "" then left = left + " left"
    card.name = entry.title
    detail = TextOr(entry.subtitle, "")
    if detail = "" and entry.playableTitle <> entry.title then detail = TextOr(entry.playableTitle, "")
    card.detail = JoinText([detail, left], "  ·  ")
    card.picture = TextOr(entry.backdropUrl, TextOr(entry.posterUrl, ""))
    card.progress = Fraction(entry.positionMs, entry.runtimeMs)
    return card
end function

function EpisodeCard(episode as object) as object
    card = NewCard("wide", episode)
    number = ""
    if episode.episodeNumber <> invalid then number = episode.episodeNumber.toStr() + ".  "
    card.name = number + TextOr(episode.title, "Episode")
    card.detail = DurationText(episode.runtimeMs)
    card.picture = TextOr(episode.imageUrl, "")
    card.watched = IsWatched(episode)
    card.progress = BookmarkFraction(episode)
    return card
end function

' What Play starts: where a title was left, then the next episode, then the title from the start.
' Invalid for a show that nobody has started, until its first episode is looked up.
function PlayTarget(item as object) as object
    if item.resumeEntry <> invalid and item.resumeEntry.resumable <> false
        return { playableRef: item.resumeEntry.playableRef, resume: true }
    end if
    if item.playableRef <> invalid and IsResumable(item) then return { playableRef: item.playableRef, resume: true }
    if item.nextUpEntry <> invalid then return { playableRef: item.nextUpEntry.playableRef, resume: false }
    if item.playableRef <> invalid then return { playableRef: item.playableRef, resume: false }
    return invalid
end function

' Everything the player needs to start a card.
function CardPlayback(card as object) as object
    item = card.item
    if card.shape = "wide" then return { playableRef: item.playableRef, resume: true }
    target = PlayTarget(item)
    if target <> invalid then return target
    return { librarySlug: item.librarySlug, titleSlug: item.titleSlug }
end function

' Specials last, as people start with season one.
function OrderedSeasons(seasons as dynamic) as object
    regular = []
    specials = []
    if seasons <> invalid
        for each season in seasons
            if season.episodeCount > 0
                if season.seasonNumber = 0 then specials.push(season) else regular.push(season)
            end if
        end for
    end if
    regular.sortBy("seasonNumber")
    regular.append(specials)
    return regular
end function

function SeasonName(season as object) as string
    if HasText(season.title) then return season.title
    if season.seasonNumber = 0 then return "Specials"
    return "Season " + season.seasonNumber.toStr()
end function

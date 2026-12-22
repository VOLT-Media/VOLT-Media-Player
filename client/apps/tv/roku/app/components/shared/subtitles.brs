' Reads WebVTT, and the SRT timings some files keep, into cues ordered by start:
' { startMs, endMs, atTop, text }. Broken cues are skipped, not fatal.
function ReadSubtitles(source as string) as object
    cues = []
    arrow = CreateObject("roRegex", "^\s*([0-9:.,]+)\s+-->\s+([0-9:.,]+)(.*)$", "")
    tags = CreateObject("roRegex", "<[^>]*>|\{\\[^}]*\}", "")
    raised = CreateObject("roRegex", "\{\\an[789]\}", "")
    line = CreateObject("roRegex", "line:(-?[0-9.]+)(%?)", "")
    cue = invalid
    for each row in source.replace(Chr(13) + Chr(10), Chr(10)).replace(Chr(13), Chr(10)).split(Chr(10))
        timing = []
        if Instr(1, row, "-->") > 0 then timing = arrow.match(row)
        if timing.count() > 2
            AddCue(cues, cue)
            cue = invalid
            startMs = CueTime(timing[1])
            endMs = CueTime(timing[2])
            if startMs >= 0 and endMs > startMs
                cue = { startMs: startMs, endMs: endMs, atTop: false, text: "" }
                place = line.match(timing[3])
                if place.count() > 1
                    value = place[1].toFloat()
                    if place[2] = "%" then cue.atTop = value < 40 else cue.atTop = value >= 0 and value < 5
                end if
            end if
        else if row.trim() = ""
            AddCue(cues, cue)
            cue = invalid
        else if cue <> invalid
            if raised.isMatch(row) then cue.atTop = true
            words = PlainText(tags.replaceAll(row, "").replace("\N", Chr(10)))
            if words.trim() <> ""
                if cue.text <> "" then cue.text = cue.text + Chr(10)
                cue.text = cue.text + words
            end if
        end if
    end for
    AddCue(cues, cue)
    cues.sortBy("startMs")
    return cues
end function

sub AddCue(cues as object, cue as object)
    if cue <> invalid and cue.text <> "" then cues.push(cue)
end sub

' Milliseconds from "01:02:03.456" or "02:03,456", or -1.
function CueTime(text as string) as integer
    parts = text.replace(",", ".").split(":")
    if parts.count() < 2 or parts.count() > 3 then return -1
    minutes = 0
    for index = 0 to parts.count() - 2
        minutes = minutes * 60 + parts[index].toInt()
    end for
    seconds = parts[parts.count() - 1].split(".")
    thousandths = 0
    if seconds.count() > 1 then thousandths = Left(seconds[1] + "000", 3).toInt()
    return minutes * 60000 + seconds[0].toInt() * 1000 + thousandths
end function

function PlainText(text as string) as string
    if Instr(1, text, "&") = 0 then return text
    for each pair in [["&lt;", "<"], ["&gt;", ">"], ["&nbsp;", " "], ["&lrm;", ""], ["&rlm;", ""], ["&quot;", Chr(34)], ["&#39;", "'"], ["&apos;", "'"], ["&amp;", "&"]]
        text = text.replace(pair[0], pair[1])
    end for
    return text
end function

' What is on screen at one moment: { top, bottom }. Overlapping lines stack in spoken order.
function SubtitlesAt(cues as object, positionMs as integer) as object
    shown = { top: "", bottom: "" }
    ' The last cue that has started, by halves.
    low = 0
    high = cues.count()
    while low < high
        middle = Int((low + high) / 2)
        if cues[middle].startMs <= positionMs then low = middle + 1 else high = middle
    end while
    first = low - 12
    if first < 0 then first = 0
    for index = first to low - 1
        cue = cues[index]
        if positionMs < cue.endMs
            place = "bottom"
            if cue.atTop then place = "top"
            if shown[place] <> "" then shown[place] = shown[place] + Chr(10)
            shown[place] = shown[place] + cue.text
        end if
    end for
    return shown
end function

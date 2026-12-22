' Parts of a video that people skip: { kind, startMs, endMs }.

' Files that name their chapters need no detection.
function ChapterSegments(chapters as dynamic) as object
    kinds = { "intro": "Intro", "opening": "Intro", "recap": "Recap", "credits": "Outro", "end credits": "Outro" }
    found = []
    if chapters = invalid then return found
    for each chapter in chapters
        if HasText(chapter.title) and chapter.endPositionMs <> invalid
            kind = kinds[LCase(chapter.title.trim())]
            if kind <> invalid then found.push({ kind: kind, startMs: chapter.startPositionMs, endMs: chapter.endPositionMs })
        end if
    end for
    return found
end function

' Intros and credits that the server found by itself.
function ServerSegments(text as string) as object
    found = []
    answer = ParseJson(text)
    if type(answer) <> "roAssociativeArray" or answer["Items"] = invalid then return found
    for each item in answer["Items"]
        startMs = Int(item["StartTicks"] / 10000)
        endMs = Int(item["EndTicks"] / 10000)
        if endMs > startMs then found.push({ kind: item["Type"], startMs: startMs, endMs: endMs })
    end for
    return found
end function

function SkipLabel(kind as string) as string
    labels = { "Intro": "Skip intro", "Outro": "Skip credits", "Recap": "Skip recap", "Preview": "Skip preview", "Commercial": "Skip ad" }
    return TextOr(labels[kind], "Skip")
end function

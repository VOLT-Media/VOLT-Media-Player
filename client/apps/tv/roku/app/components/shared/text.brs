function HasText(value as dynamic) as boolean
    return GetInterface(value, "ifString") <> invalid and value.trim() <> ""
end function

function TextOr(value as dynamic, other as string) as string
    if HasText(value) then return value
    return other
end function

function JoinText(parts as object, separator as string) as string
    text = ""
    for each part in parts
        if HasText(part)
            if text <> "" then text = text + separator
            text = text + part
        end if
    end for
    return text
end function

function DurationText(milliseconds as dynamic) as string
    if milliseconds = invalid or milliseconds < 60000 then return ""
    minutes = Int(milliseconds / 60000)
    if minutes < 60 then return minutes.toStr() + " min"
    hours = Int(minutes / 60)
    if minutes mod 60 = 0 then return hours.toStr() + " h"
    return hours.toStr() + " h " + (minutes mod 60).toStr() + " min"
end function

' How much was watched, from 0 to 1.
function Fraction(position as dynamic, runtime as dynamic) as float
    if position = invalid or runtime = invalid or position <= 0 or runtime <= 0 then return 0
    if position >= runtime then return 1
    return position / runtime
end function

function BookmarkFraction(item as object) as float
    if item.bookmark = invalid or item.bookmark.resumable <> true then return 0
    runtime = item.bookmark.runtimeMs
    if runtime = invalid then runtime = item.runtimeMs
    return Fraction(item.bookmark.positionMs, runtime)
end function

function IsWatched(item as object) as boolean
    return item.userData <> invalid and item.userData.played = true
end function

function IsResumable(item as object) as boolean
    return item.bookmark <> invalid and item.bookmark.resumable = true
end function

' Moves the remote to one part of this screen. A screen that waits remembers it for later.
sub Focus(node as object)
    m.focused = node
    if m.top.active then node.setFocus(true)
end sub

sub OnActive()
    if m.top.active then TakeFocusBack()
end sub

sub TakeFocusBack()
    if m.focused <> invalid then m.focused.setFocus(true) else m.top.setFocus(true)
end sub

' True when the remote is on this node or inside it.
function Has(node as object) as boolean
    return node <> invalid and node.visible and node.isInFocusChain()
end function

' A timer that calls `callback`. Set control to "start" to begin.
function AddTimer(seconds as float, callback as string, repeats = false as boolean) as object
    timer = Add(m.top, "Timer", { duration: seconds, repeat: repeats })
    timer.observeField("fire", callback)
    return timer
end function

' Hands the server's answer about where this visit stands to the app. See net/session.brs.
sub GoToStage(answer as object)
    m.top.getScene().callFunc("ShowStage", answer)
end sub

sub GoBack()
    m.top.getScene().callFunc("Pop", {})
end sub

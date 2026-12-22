' Stands in for source/main.brs in the simulator, and prints what is on screen so the tests can
' read it: every visible text, and what has the focus.
sub Main()
    screen = CreateObject("roSGScreen")
    port = CreateObject("roMessagePort")
    screen.setMessagePort(port)
    scene = screen.CreateScene("MainScene")
    screen.show()
    before = ""
    while true
        message = wait(150, port)
        if type(message) = "roSGScreenEvent" and message.isScreenClosed()
            print "SPY closed"
            return
        end if
        seen = { texts: [], focus: "" }
        Look(scene, seen)
        if scene.dialog <> invalid then Look(scene.dialog, seen)
        now = FormatJson(seen)
        if now <> before then print "SPY " + now
        before = now
    end while
end sub

sub Look(node as object, seen as object)
    if node.hasField("visible") and not node.visible then return
    kind = node.subtype()
    if node.hasFocus() then seen.focus = kind
    if kind = "PillButton"
        mark = ""
        if node.lit then mark = "> "
        if node.chosen then mark = mark + "* "
        seen.texts.push(mark + node.text)
        return
    else if kind = "RowList"
        if node.hasFocus() then seen.at = node.rowItemFocused
        if node.content <> invalid
            for each row in node.content.getChildren(-1, 0)
                seen.texts.push("# " + row.title)
                Cards(row, seen)
            end for
        end if
        return
    else if kind = "MarkupGrid"
        if node.hasFocus() then seen.at = [0, node.itemFocused]
        if node.content <> invalid then Cards(node.content, seen)
        return
    else if kind = "Video"
        seen.video = { state: node.state, position: Int(node.position) }
        content = node.content
        if content <> invalid then seen.video.content = { url: content.url, format: content.streamFormat, headers: content.HttpHeaders, start: content.playStart, title: content.title, secondTitle: content.secondaryTitle }
        return
    else if kind = "DynamicMiniKeyboard" or kind = "StandardKeyboardDialog"
        if node.isInFocusChain() then seen.focus = kind
        seen.texts.push(kind + ": " + node.text)
        if kind = "StandardKeyboardDialog" then seen.texts.push(node.title)
        return
    else if kind = "Label"
        if node.text <> "" then seen.texts.push(node.text)
        return
    end if
    for each child in node.getChildren(-1, 0)
        Look(child, seen)
    end for
end sub

sub Cards(row as object, seen as object)
    for each card in row.getChildren(-1, 0)
        text = "- " + card.name
        if card.watched then text = text + " (watched)"
        if card.progress > 0 then text = text + " (" + Int(card.progress * 100).toStr() + "%)"
        seen.texts.push(text)
    end for
end sub

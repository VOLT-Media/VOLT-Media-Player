sub Build(shape as string)
    m.shape = shape
    m.top.removeChildrenIndex(m.top.getChildCount(), 0)
    colors = Theme()
    m.width = 220
    m.height = 330
    if shape = "wide"
        m.width = 400
        m.height = 225
    end if
    Add(m.top, "Rectangle", { color: colors.card, translation: [10, 10], width: m.width, height: m.height })
    m.instead = AddText(m.top, "strong", "", 26, 10, m.width - 32, 4)
    m.instead.setFields({ height: m.height, horizAlign: "center", vertAlign: "center", color: colors.quiet })
    m.art = Add(m.top, "Poster", { translation: [10, 10], width: m.width, height: m.height, loadWidth: m.width, loadHeight: m.height, loadDisplayMode: "scaleToZoom" })
    m.bar = Add(m.top, "Group", { translation: [10, m.height + 2] })
    Add(m.bar, "Rectangle", { color: colors.line, width: m.width, height: 8 })
    m.done = Add(m.bar, "Rectangle", { color: colors.main, width: 0, height: 8 })
    m.mark = Add(m.top, "Group", { translation: [m.width - 42, 22] })
    AddPicture(m.mark, "pill.9", 0, 0, 40, 40, colors.page)
    check = AddText(m.mark, "small", "✓", 0, 0, 40)
    check.setFields({ height: 40, horizAlign: "center", vertAlign: "center", color: colors.main })
    AddPicture(m.top, "picture-corners.9", 10, 10, m.width, m.height)
    m.ring = AddPicture(m.top, "picture-ring.9", 2, 2, m.width + 16, m.height + 16, colors.main)
    m.name = AddText(m.top, "strong", "", 10, m.height + 28, m.width)
    m.detail = AddText(m.top, "small", "", 10, m.height + 60, m.width)
    m.detail.color = colors.quiet
end sub

sub Show()
    card = m.top.itemContent
    if card = invalid then return
    if m.shape <> card.shape then Build(card.shape)
    ShowPicture(m.art, card.picture)
    m.instead.text = card.name
    m.name.text = card.name
    m.detail.text = card.detail
    m.mark.visible = card.watched
    m.bar.visible = card.progress > 0 and not card.watched
    m.done.width = m.width * card.progress
    Light()
end sub

sub Light()
    if m.ring <> invalid then m.ring.visible = m.top.itemHasFocus and (m.top.rowListHasFocus or m.top.gridHasFocus)
end sub

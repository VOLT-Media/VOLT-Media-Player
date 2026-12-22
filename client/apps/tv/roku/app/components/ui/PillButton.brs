sub init()
    m.ring = AddPicture(m.top, "pill-ring.9", -8, -8, 0, 88, Theme().main)
    m.body = AddPicture(m.top, "pill.9", 0, 0, 0, 72)
    m.line = AddPicture(m.top, "pill-line.9", 0, 0, 0, 72, Theme().line)
    m.label = AddText(m.top, "strong", "", 36, 0)
    m.label.height = 72
    m.label.vertAlign = "center"
end sub

sub Draw()
    colors = Theme()
    if m.label.text <> m.top.text or m.top.size = 0
        m.label.text = m.top.text
        width = Int(m.label.boundingRect().width) + 72
        m.ring.width = width + 16
        m.body.width = width
        m.line.width = width
        m.top.size = width
    end if
    fill = colors.card
    words = colors.text
    if m.top.lit or (m.top.chosen and m.top.look = "tab")
        fill = colors.text
        words = colors.page
    else if m.top.look = "main" or m.top.chosen
        fill = colors.main
        words = colors.page
    end if
    m.body.blendColor = fill
    m.label.color = words
    m.line.visible = fill = colors.card
    m.ring.visible = m.top.lit
end sub

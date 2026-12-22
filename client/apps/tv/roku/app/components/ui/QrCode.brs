sub Draw()
    m.top.removeChildrenIndex(m.top.getChildCount(), 0)
    rows = invalid
    if m.top.text <> "" then rows = MakeQr(m.top.text)
    m.top.visible = rows <> invalid
    if rows = invalid then return
    AddPicture(m.top, "card.9", 0, 0, 440, 440)
    ' Phones want four empty squares around a code.
    square = Int(440 / (rows.count() + 8))
    edge = Int((440 - square * rows.count()) / 2)
    for y = 0 to rows.count() - 1
        start = -1
        for x = 0 to rows.count()
            dark = false
            if x < rows.count() then dark = rows[y][x] = 1
            if dark and start < 0
                start = x
            else if not dark and start >= 0
                Add(m.top, "Rectangle", { color: "#000000", translation: [edge + start * square, edge + y * square], width: (x - start) * square, height: square })
                start = -1
            end if
        end for
    end for
end sub

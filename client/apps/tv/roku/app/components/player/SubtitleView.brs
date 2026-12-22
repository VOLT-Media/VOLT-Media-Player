sub Restyle()
    m.top.removeChildrenIndex(m.top.getChildCount(), 0)
    choices = m.top.choices
    size = { "small": 38, "medium": 48, "large": 62, "huge": 80 }[choices.size]
    m.font = FontOf("Inter-SemiBold", size)
    m.color = { "white": "#FFFFFF", "yellow": "#FFE066", "cyan": "#7FE9FF" }[choices.color]
    m.blocks = { "top": AddBlock(), "bottom": AddBlock() }
    Draw()
end sub

function AddBlock() as object
    block = { group: Add(m.top, "Group"), labels: [] }
    if m.top.choices.background = "outline"
        ' Labels have no outline of their own, so darker copies stand behind.
        for each shift in [[-3, 0], [3, 0], [0, -3], [0, 3], [2, 4]]
            block.labels.push(AddLine(block.group, "#000000", shift[0], shift[1]))
        end for
    else
        opacity = 0.65
        if m.top.choices.background = "solid" then opacity = 1
        block.shade = Add(block.group, "Rectangle", { color: "#000000", opacity: opacity })
    end if
    block.labels.push(AddLine(block.group, m.color, 0, 0))
    return block
end function

function AddLine(group as object, color as string, x as integer, y as integer) as object
    line = Add(group, "Label", { width: 1640, wrap: true, horizAlign: "center", color: color, translation: [x, y], lineSpacing: 6 })
    line.font = m.font
    return line
end function

sub Draw()
    if m.blocks = invalid then return
    position = m.top.choices.position
    above = m.top.topText
    below = m.top.bottomText
    if position = "top"
        if above <> "" and below <> "" then above = above + Chr(10)
        above = above + below
        below = ""
    end if
    Place(m.blocks["top"], above, 60, false)
    bottom = 1010
    if position = "raised" then bottom = 860
    Place(m.blocks["bottom"], below, bottom, true)
end sub

' The block starts at `y`, or ends there when it stands on it.
sub Place(block as object, text as string, y as integer, stands as boolean)
    block.group.visible = text <> ""
    if text = "" then return
    for each label in block.labels
        label.text = text
    end for
    size = block.labels[block.labels.count() - 1].boundingRect()
    if stands then y = y - size.height
    block.group.translation = [140, y]
    if block.shade <> invalid
        block.shade.translation = [size.x - 20, -10]
        block.shade.width = size.width + 40
        block.shade.height = size.height + 20
    end if
end sub

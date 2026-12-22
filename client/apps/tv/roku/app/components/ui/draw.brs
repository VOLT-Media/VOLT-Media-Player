' The look every screen shares, as set out in VOLT's design rules, and short ways to draw it.

function Theme() as object
    return {
        page: "#0B0C12", card: "#16181F", line: "#2A2D38", text: "#F4F5F0", quiet: "#A6AAB8", main: "#5FD3D0", warning: "#FFB547",
        left: 96, width: 1728
    }
end function

function Add(parent as object, kind as string, fields = {} as object) as object
    node = CreateObject("roSGNode", kind)
    node.setFields(fields)
    parent.appendChild(node)
    return node
end function

' Styles: "title" for the name of a page or film, "heading", "strong", "body" and "small".
function TextFont(style as string) as object
    styles = {
        "title": ["Unbounded-ExtraBold", 44], "heading": ["Inter-SemiBold", 30], "strong": ["Inter-SemiBold", 24],
        "body": ["Inter-Regular", 26], "small": ["Inter-Regular", 22], "code": ["Inter-SemiBold", 52]
    }
    return FontOf(styles[style][0], styles[style][1])
end function

function FontOf(name as string, size as integer) as object
    font = CreateObject("roSGNode", "Font")
    font.uri = "pkg:/fonts/" + name + ".ttf"
    font.size = size
    return font
end function

' More than one line when `lines` says so. A longer text ends in "…".
function AddText(parent as object, style as string, text as string, x as float, y as float, width = 0 as float, lines = 1 as integer) as object
    label = Add(parent, "Label", { text: text, translation: [x, y], color: Theme().text })
    label.font = TextFont(style)
    if width > 0 then label.width = width
    if lines > 1
        label.wrap = true
        label.maxLines = lines
        label.lineSpacing = 8
    end if
    return label
end function

function AddPicture(parent as object, name as string, x as float, y as float, width as float, height as float, color = "#FFFFFF" as string) as object
    return Add(parent, "Poster", { uri: "pkg:/images/" + name + ".png", translation: [x, y], width: width, height: height, blendColor: color })
end function

function AddCard(parent as object, x as float, y as float, width as float, height as float) as object
    group = Add(parent, "Group", { translation: [x, y] })
    AddPicture(group, "card.9", 0, 0, width, height, Theme().card)
    AddPicture(group, "card-line.9", 0, 0, width, height, Theme().line)
    return group
end function

' A page with nothing to show yet: a short heading and one sentence.
function AddNotice(parent as object, y as float, heading as string, text as string) as object
    look = Theme()
    card = AddCard(parent, look.left, y, look.width, 240)
    title = AddText(card, "heading", heading, 60, 70, look.width - 120)
    title.horizAlign = "center"
    words = AddText(card, "body", text, 200, 124, look.width - 400, 2)
    words.horizAlign = "center"
    words.color = look.quiet
    return card
end function

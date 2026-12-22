sub init()
    m.row = Add(m.top, "Group")
    m.places = []
    m.top.focusable = true
    m.top.observeField("focusedChild", "Light")
end sub

sub Draw()
    before = ""
    if m.ids <> invalid and m.top.index < m.ids.count() then before = m.ids[m.top.index]
    buttons = m.top.buttons
    m.ids = []
    m.places = []
    index = m.top.index
    if index >= buttons.count() then index = buttons.count() - 1
    if index < 0 then index = 0
    place = 0
    for number = 0 to buttons.count() - 1
        button = buttons[number]
        node = m.row.getChild(number)
        if node = invalid then node = Add(m.row, "PillButton")
        look = ""
        if button.look <> invalid then look = button.look
        node.setFields({ look: look, chosen: button.chosen = true, text: button.text })
        m.ids.push(button.id)
        if button.id = before then index = number
        size = node.size
        if m.top.vertical
            node.translation = [0, place]
            size = 72
        else
            node.translation = [place, 0]
        end if
        m.places.push([place, size])
        place = place + size + 24
    end for
    while m.row.getChildCount() > buttons.count()
        m.row.removeChildIndex(buttons.count())
    end while
    m.top.index = index
    Light()
end sub

sub Light()
    if m.places.count() = 0 or m.top.index >= m.places.count() then return
    ' Keep the button someone is on in view.
    place = m.places[m.top.index]
    axis = 0
    if m.top.vertical then axis = 1
    offset = m.row.translation[axis]
    if place[0] + offset < 0 then offset = -place[0]
    if place[0] + place[1] + offset > m.top.room then offset = m.top.room - place[0] - place[1]
    m.row.translation = [offset * (1 - axis), offset * axis]
    focused = m.top.hasFocus()
    for number = 0 to m.places.count() - 1
        node = m.row.getChild(number)
        node.lit = focused and number = m.top.index
        node.visible = m.places[number][0] + offset > -1 and m.places[number][0] + m.places[number][1] + offset < m.top.room + 1
    end for
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press or m.places.count() = 0 then return false
    if key = "OK"
        m.top.pressed = m.ids[m.top.index]
        return true
    end if
    if m.top.vertical then ways = ["up", "down"] else ways = ["left", "right"]
    target = m.top.index
    if key = ways[0] then target = target - 1
    if key = ways[1] then target = target + 1
    if target = m.top.index or target < 0 or target >= m.places.count() then return false
    m.top.index = target
    m.top.moved = m.ids[target]
    return true
end function

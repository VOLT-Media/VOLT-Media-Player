sub init()
    m.sections = {}
    m.stage = Add(m.top, "Group")
    m.header = Add(m.top, "Group")
    AddPicture(m.header, "logo", Theme().left, 51, 190, 50)
    m.tabs = Add(m.header, "ButtonRow", { translation: [Theme().left + 230, 40], room: Theme().width - 230 })
    m.tabs.observeField("moved", "OnMoved")
    m.tabs.observeField("pressed", "OnPressed")
    m.delay = AddTimer(0.35, "Open")
    m.chosen = "home"
    m.libraries = []
    ShowTabs()
    Focus(m.tabs)
    Open()
    EnterSection()
    AskGraph("Libraries", {}, "OnLibraries")
end sub

sub OnLibraries(event as object)
    answer = event.getData()
    if not answer.ok then return
    for each library in answer.data.playerLibraries
        if library.isMusic <> true then m.libraries.push(library)
    end for
    ShowTabs()
end sub

sub ShowTabs()
    buttons = [{ id: "home", text: "Home" }]
    for each library in m.libraries
        buttons.push({ id: "library:" + library.slug, text: library.name })
    end for
    buttons.append([{ id: "list", text: "My List" }, { id: "search", text: "Search" }, { id: "settings", text: "Settings" }])
    for each button in buttons
        button.look = "tab"
        button.chosen = button.id = m.chosen
    end for
    m.tabs.buttons = buttons
end sub

' Moving along the names shows each section, once the remote rests for a moment.
sub OnMoved(event as object)
    m.chosen = event.getData()
    m.delay.control = "stop"
    m.delay.control = "start"
end sub

sub OnPressed(event as object)
    m.chosen = event.getData()
    Open()
    EnterSection()
end sub

sub Open()
    m.delay.control = "stop"
    ShowTabs()
    if m.section <> invalid and m.section.id = m.chosen then return
    if m.section <> invalid then m.section.visible = false
    if not m.sections.doesExist(m.chosen)
        kinds = { home: "HomeSection", list: "LibrarySection", search: "SearchSection", settings: "SettingsSection" }
        kind = kinds[m.chosen]
        details = {}
        if kind = invalid
            kind = "LibrarySection"
            for each library in m.libraries
                if "library:" + library.slug = m.chosen then details = { library: library }
            end for
        end if
        section = Add(m.stage, kind, { id: m.chosen })
        section.details = details
        m.sections[m.chosen] = section
    end if
    m.section = m.sections[m.chosen]
    m.section.visible = true
end sub

sub EnterSection()
    Focus(m.section)
    m.section.active = true
end sub

sub LeaveSection()
    m.section.active = false
    Focus(m.tabs)
end sub

sub OnActive()
    ' A section takes the remote back by itself, as it knows where it was.
    if m.focused <> invalid and m.section <> invalid and m.focused.isSameNode(m.section)
        m.section.active = m.top.active
    else if m.top.active
        TakeFocusBack()
    end if
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if Has(m.tabs)
        if key = "down"
            Open()
            EnterSection()
            return true
        else if key = "back" and m.chosen <> "home"
            m.chosen = "home"
            m.tabs.index = 0
            Open()
            return true
        end if
    else if key = "up" or key = "back"
        LeaveSection()
        return true
    end if
    return false
end function

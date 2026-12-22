sub init()
    look = Theme()
    AddPicture(m.top, "logo", 865, 90, 190, 50)
    card = AddCard(m.top, 240, 180, 1440, 780)
    AddText(card, "title", "Choose your server", 60, 60)
    m.words = AddText(card, "body", "", 60, 140, 1320, 2)
    m.words.color = look.quiet
    m.servers = Add(card, "ButtonRow", { translation: [60, 240], vertical: true, room: 264 })
    m.problem = AddText(card, "body", "", 60, 530, 1320, 2)
    m.problem.color = look.warning
    m.actions = Add(card, "ButtonRow", { translation: [60, 640], room: 1320 })
    m.actions.buttons = [{ id: "type", text: "Type an address" }, { id: "again", text: "Search again" }]
    m.servers.observeField("pressed", "OnServer")
    m.actions.observeField("pressed", "OnAction")
    Focus(m.actions)
    Find()
end sub

sub Find()
    m.found = []
    m.servers.buttons = []
    m.words.text = "Looking for VOLT servers in your home network…"
    m.finder = CreateObject("roSGNode", "FinderTask")
    m.finder.observeField("found", "OnFound")
    m.finder.observeField("finished", "OnFinished")
    m.finder.control = "RUN"
end sub

sub OnFound(event as object)
    m.found.push(event.getData())
    buttons = []
    for each origin in m.found
        look = ""
        if origin = m.found[0] then look = "main"
        buttons.push({ id: origin, text: origin.replace("http://", "").replace(":7070", ""), look: look })
    end for
    m.servers.buttons = buttons
    m.words.text = "Found in your home network. Choose the one to use."
    if m.found.count() = 1 and m.typing = invalid and m.asked = invalid then Focus(m.servers)
end sub

sub OnFinished()
    if m.found.count() = 0 then m.words.text = "No server found. Check that VOLT is running and that this Roku uses the same network, or type its address."
end sub

sub OnServer(event as object)
    ConnectTo(event.getData())
end sub

sub OnAction(event as object)
    if event.getData() = "again"
        m.problem.text = ""
        Find()
    else
        AskForText({ title: "Server address", message: "The address you open VOLT with in a browser, such as 192.168.1.20 or https://volt.example.com", text: m.typed, button: "Connect" }, ConnectTyped)
    end if
end sub

sub ConnectTyped(text as string)
    m.typed = text
    ConnectTo(text)
end sub

sub ConnectTo(address as string)
    if m.asked <> invalid then return
    m.problem.color = Theme().quiet
    m.problem.text = "Connecting…"
    m.asked = Ask("connect", { address: address }, "OnConnected")
end sub

sub OnConnected(event as object)
    m.asked = invalid
    answer = event.getData()
    if answer.ok
        GoToStage(answer)
    else
        m.problem.color = Theme().warning
        m.problem.text = answer.message
    end if
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if key = "down" and Has(m.servers)
        Focus(m.actions)
        return true
    else if key = "up" and Has(m.actions) and m.found.count() > 0
        Focus(m.servers)
        return true
    end if
    return false
end function

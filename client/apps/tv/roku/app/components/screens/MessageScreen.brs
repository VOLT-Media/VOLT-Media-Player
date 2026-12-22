sub init()
    look = Theme()
    AddPicture(m.top, "logo", 865, 140, 190, 50)
    card = AddCard(m.top, 390, 230, 1140, 620)
    m.title = AddText(card, "title", "", 60, 60, 1020)
    m.words = AddText(card, "body", "", 60, 150, 1020, 4)
    m.words.color = look.quiet
    m.code = AddText(card, "code", "", 60, 330, 1020)
    m.actions = Add(card, "ButtonRow", { translation: [60, 480], room: 1020 })
    m.actions.observeField("pressed", "OnAction")
    m.top.observeField("details", "Show")
    m.timer = AddTimer(3, "Check")
    m.top.observeField("closing", "OnClosing")
    Focus(m.actions)
end sub

sub Show()
    details = m.top.details
    m.stage = details.stage
    server = m.global.server.serverName
    m.code.text = ""
    buttons = [{ id: "again", text: "Try again", look: "main" }, { id: "other", text: "Use another server" }]
    if m.stage = "approval"
        m.title.text = "Approve this Roku"
        m.words.text = "Ask the owner of " + server + " to open Server settings → Devices and approve this Roku. Check that they see the same code. This screen continues by itself."
        m.code.text = details.code
        buttons = [buttons[1]]
    else if m.stage = "denied"
        m.title.text = "This Roku was turned away"
        m.words.text = "The owner of " + server + " can still let it in under Server settings → Devices."
    else if m.stage = "ownerSetup"
        m.title.text = "Finish setting up VOLT"
        m.words.text = "This server doesn’t have an owner yet. Open " + m.global.server.origin + " on a computer in your home to create the first account. This screen continues by itself."
        buttons = [buttons[1]]
    else
        m.title.text = "Can’t reach " + server
        m.words.text = details.message
    end if
    m.actions.buttons = buttons
    m.asked = invalid
    if m.stage = "approval" or m.stage = "ownerSetup" then m.timer.control = "start"
end sub

sub Check()
    kind = "open"
    if m.stage = "approval" then kind = "approval"
    m.asked = Ask(kind, {}, "OnChecked")
end sub

sub OnChecked(event as object)
    if m.top.closing then return
    answer = event.getData()
    m.asked = invalid
    if not answer.ok or (answer.stage = m.stage and m.stage <> "unavailable" and answer.code = m.top.details.code)
        ' Still the same, or the server is away for a moment.
        if m.stage = "approval" or m.stage = "ownerSetup" then m.timer.control = "start"
        if not answer.ok and m.stage = "unavailable" then m.words.text = answer.message
        return
    end if
    GoToStage(answer)
end sub

sub OnAction(event as object)
    if event.getData() = "other"
        OpenScreen("ConnectScreen", {})
    else if m.asked = invalid
        m.words.text = "Trying…"
        Check()
    end if
end sub

sub OnClosing()
    m.timer.control = "stop"
end sub

sub init()
    look = Theme()
    AddPicture(m.top, "logo", 865, 90, 190, 50)
    card = AddCard(m.top, 390, 180, 1140, 780)
    AddText(card, "title", "Who’s watching?", 60, 60)
    m.people = Add(card, "ButtonRow", { translation: [60, 160], vertical: true, room: 360 })
    m.problem = AddText(card, "body", "", 60, 550, 1020, 2)
    m.problem.color = look.warning
    m.actions = Add(card, "ButtonRow", { translation: [60, 650], room: 1020 })
    m.actions.buttons = [{ id: "new", text: "Sign in someone else" }, { id: "other", text: "Use another server" }]
    m.people.observeField("pressed", "OnPerson")
    m.actions.observeField("pressed", "OnAction")
    ShowPeople()
    Focus(m.people)
end sub

sub ShowPeople()
    buttons = []
    for each account in m.global.server.accounts
        buttons.push({ id: account.userId, text: account.displayName })
    end for
    m.people.buttons = buttons
    if buttons.count() = 0 then GoToStage({ ok: true, stage: "signIn" })
end sub

sub OnPerson(event as object)
    if m.asked <> invalid then return
    m.person = event.getData()
    SwitchTo(invalid)
end sub

sub SwitchTo(pin as dynamic)
    m.problem.color = Theme().quiet
    m.problem.text = "Signing in…"
    m.asked = Ask("switchTo", { userId: m.person, pin: pin }, "OnSwitched")
end sub

sub OnSwitched(event as object)
    m.asked = invalid
    answer = event.getData()
    if answer.ok
        GoToStage(answer)
    else if answer.code = "PIN_REQUIRED"
        m.problem.text = ""
        AskForText({ title: "Enter your PIN", message: "This account asks for a PIN on shared devices.", secret: true }, SwitchTo)
    else
        m.problem.color = Theme().warning
        m.problem.text = answer.message
        ShowPeople()
    end if
end sub

sub OnAction(event as object)
    if event.getData() = "new" then OpenScreen("SignInScreen", {}) else OpenScreen("ConnectScreen", {})
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if key = "down" and Has(m.people)
        Focus(m.actions)
        return true
    else if key = "up" and Has(m.actions)
        Focus(m.people)
        return true
    end if
    return false
end function

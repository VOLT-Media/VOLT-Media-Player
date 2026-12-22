sub init()
    look = Theme()
    AddPicture(m.top, "logo", 865, 120, 190, 50)
    card = AddCard(m.top, 240, 210, 1440, 700)
    title = AddText(card, "title", "Sign in with" + Chr(10) + "your phone", 60, 60, 720, 2)
    title.lineSpacing = 0
    m.words = AddText(card, "body", "Scan the QR code with a phone or computer that is already signed in." + Chr(10) + Chr(10) + "No camera? Open Settings → Sign in a device there and enter this code:", 60, 190, 720, 6)
    m.words.color = look.quiet
    m.digits = Add(card, "Group", { translation: [60, 396] })
    m.note = AddText(card, "body", "", 60, 502, 720, 2)
    m.note.color = look.quiet
    m.qr = Add(card, "QrCode", { translation: [900, 130] })
    m.actions = Add(card, "ButtonRow", { translation: [60, 590], room: 1320 })
    m.actions.buttons = [{ id: "password", text: "Use username and password" }, { id: "other", text: "Use another server" }]
    m.actions.observeField("pressed", "OnAction")
    m.timer = AddTimer(3, "Check")
    m.top.observeField("closing", "OnClosing")
    Focus(m.actions)
    GetCode()
end sub

sub GetCode()
    Say("Getting a code…")
    Ask("code", {}, "OnCode")
end sub

sub Say(text as string, warning = false as boolean)
    m.note.text = text
    if warning then m.note.color = Theme().warning else m.note.color = Theme().quiet
end sub

sub OnCode(event as object)
    if m.top.closing then return
    answer = event.getData()
    if not answer.ok
        m.secret = invalid
        Say(answer.message, true)
        ' The server may be back in a moment.
        m.timer.control = "start"
        return
    end if
    m.secret = answer.secret
    m.qr.text = answer.link
    m.digits.removeChildrenIndex(m.digits.getChildCount(), 0)
    place = 0
    for index = 1 to Len(answer.code)
        AddPicture(m.digits, "card.9", place, 0, 72, 88, Theme().page)
        AddPicture(m.digits, "card-line.9", place, 0, 72, 88, Theme().line)
        digit = AddText(m.digits, "heading", Mid(answer.code, index, 1), place, 0, 72)
        digit.font = FontOf("Inter-SemiBold", 44)
        digit.setFields({ height: 88, horizAlign: "center", vertAlign: "center" })
        place = place + 80
        if index = 3 then place = place + 24
    end for
    Say("Waiting for approval…")
    m.timer.control = "start"
end sub

sub Check()
    if m.top.closing then return
    if m.secret = invalid then GetCode() else Ask("codeStatus", { secret: m.secret }, "OnChecked")
end sub

sub OnChecked(event as object)
    if m.top.closing then return
    answer = event.getData()
    if not answer.ok
        Say(answer.message, true)
        m.secret = invalid
        m.timer.control = "start"
    else if answer.stage = "waiting"
        m.timer.control = "start"
    else if answer.stage = "expired"
        GetCode()
    else
        GoToStage(answer)
    end if
end sub

sub OnClosing()
    m.timer.control = "stop"
end sub

' With a username and password ------------------------------------------------------------

sub OnAction(event as object)
    if event.getData() = "other"
        OpenScreen("ConnectScreen", {})
    else if m.asked = invalid
        AskForText({ title: "Username", message: "Use the same username and password as on your other devices.", text: m.username }, OnUsername)
    end if
end sub

sub OnUsername(text as string)
    m.username = text
    if text.trim() <> "" then AskForText({ title: "Password", message: "The password for " + text + ".", secret: true, button: "Sign in" }, OnPassword)
end sub

sub OnPassword(text as string)
    m.login = { username: m.username, password: text }
    SendLogin()
end sub

sub SendLogin()
    Say("Signing in…")
    m.asked = Ask("signIn", m.login, "OnSignedIn")
end sub

sub OnSignedIn(event as object)
    m.asked = invalid
    if m.top.closing then return
    answer = event.getData()
    if answer.ok
        GoToStage(answer)
    else if answer.code = "PIN_REQUIRED"
        AskForText({ title: "Enter your PIN", message: "This account asks for a PIN on shared devices.", secret: true }, OnPin)
    else if answer.code = "TWO_FACTOR_REQUIRED" or answer.code = "TWO_FACTOR_INVALID"
        words = "Enter the 6 digits from your authenticator app, or one of your recovery codes."
        if answer.code = "TWO_FACTOR_INVALID" then words = answer.message
        AskForText({ title: "Two-step code", message: words }, OnTwoStep)
    else
        Say(answer.message, true)
    end if
end sub

sub OnPin(text as string)
    m.login.pin = text
    SendLogin()
end sub

sub OnTwoStep(text as string)
    m.login.twoFactorCode = text.trim()
    SendLogin()
end sub

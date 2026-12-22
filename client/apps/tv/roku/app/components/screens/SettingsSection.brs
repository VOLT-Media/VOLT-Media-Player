sub init()
    look = Theme()
    server = m.global.server
    AddText(m.top, "title", "Settings", look.left, 150)
    playback = AddCard(m.top, look.left, 240, look.width, 300)
    AddText(playback, "heading", "Highest picture quality", 48, 40)
    words = AddText(playback, "body", "Automatic uses the best this Roku and TV can show. Choose less if videos stop to load.", 48, 88, look.width - 96)
    words.color = look.quiet
    m.quality = Add(playback, "ButtonRow", { translation: [48, 150], room: look.width - 96 })
    more = AddText(playback, "small", "Languages, subtitles and skipping intros follow what you chose in VOLT on your phone or computer.", 48, 244, look.width - 96)
    more.color = look.quiet
    account = AddCard(m.top, look.left, 570, look.width, 300)
    name = ""
    for each person in server.accounts
        if person.userId = server.userId then name = person.displayName
    end for
    AddText(account, "heading", "Signed in as " + name, 48, 40, look.width - 96)
    where = AddText(account, "body", server.serverName + "  ·  " + server.origin, 48, 88, look.width - 96)
    where.color = look.quiet
    m.actions = Add(account, "ButtonRow", { translation: [48, 150], room: look.width - 96 })
    m.actions.buttons = [{ id: "switch", text: "Switch person" }, { id: "signOut", text: "Sign out" }, { id: "other", text: "Use another server" }]
    app = CreateObject("roAppInfo")
    version = AddText(m.top, "small", "VOLT for Roku " + app.GetVersion() + "  ·  MIT or Apache-2.0. Fonts: Inter and Unbounded, SIL Open Font License.", look.left, 910, look.width)
    version.color = look.quiet
    m.quality.observeField("pressed", "OnQuality")
    m.actions.observeField("pressed", "OnAction")
    ShowQuality()
    m.global.observeField("quality", "ShowQuality")
    Focus(m.quality)
end sub

sub ShowQuality()
    buttons = QualityChoices()
    for each button in buttons
        button.chosen = button.id = m.global.quality
    end for
    m.quality.buttons = buttons
end sub

sub OnQuality(event as object)
    m.top.getScene().callFunc("ChooseQuality", event.getData())
end sub

sub OnAction(event as object)
    if event.getData() = "signOut"
        Ask("signOut", {}, "OnSignedOut")
    else if event.getData() = "switch"
        Ask("accounts", {}, "OnSignedOut")
    else
        OpenScreen("ConnectScreen", {})
    end if
end sub

sub OnSignedOut(event as object)
    if event.getData().ok then GoToStage(event.getData())
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if key = "down" and Has(m.quality)
        Focus(m.actions)
        return true
    else if key = "up" and Has(m.actions)
        Focus(m.quality)
        return true
    end if
    return false
end function

sub init()
    look = Theme()
    m.top.backgroundUri = ""
    m.top.backgroundColor = look.page
    ' Roku's own dialogs and keyboard, in VOLT's colours.
    palette = CreateObject("roSGNode", "RSGPalette")
    palette.colors = {
        "DialogBackgroundColor": look.card, "DialogItemColor": look.main, "DialogTextColor": look.text,
        "DialogFocusColor": look.text, "DialogFocusItemColor": look.page, "DialogSecondaryTextColor": look.quiet,
        "DialogSecondaryItemColor": look.line, "DialogInputFieldColor": look.page, "DialogKeyboardColor": look.page, "DialogFootprintColor": look.line
    }
    m.top.palette = palette
    m.screens = []
    m.stack = Add(m.top, "Group")
    m.logo = AddPicture(m.top, "logo", 865, 515, 190, 50)

    settings = CreateObject("roRegistrySection", "settings")
    quality = "auto"
    if settings.exists("quality") then quality = settings.read("quality")
    server = CreateObject("roSGNode", "ServerTask")
    m.global.addFields({ server: server, preferences: ReadPreferences(invalid), quality: quality })
    server.observeField("interrupted", "OnInterrupted")
    server.observeField("ready", "Open")
    server.control = "RUN"
end sub

sub Open()
    Ask("open", {}, "OnOpened")
end sub

sub OnOpened(event as object)
    answer = event.getData()
    if not answer.ok then answer.stage = "unavailable"
    ShowStage(answer)
end sub

' Signed out, or no longer approved, while using the app.
sub OnInterrupted()
    if m.stage <> "ready" then return
    m.stage = ""
    Open()
end sub

sub ShowStage(answer as object)
    m.stage = answer.stage
    names = { "ready": "MainScreen", "connect": "ConnectScreen", "accounts": "AccountsScreen", "signIn": "SignInScreen" }
    name = names[m.stage]
    if name = invalid then name = "MessageScreen"
    if m.stage = "ready" then m.global.preferences = ReadPreferences(answer.preferences)
    while m.screens.count() > 0
        Drop()
    end while
    if m.top.dialog <> invalid then m.top.dialog.close = true
    Push({ name: name, details: answer })
    if not m.logo.visible then return
    m.logo.visible = false
    m.top.signalBeacon("AppLaunchComplete")
end sub

sub Push(screen as object)
    if m.screens.count() > 0
        below = m.screens.peek()
        below.active = false
        below.visible = false
    end if
    node = Add(m.stack, screen.name)
    m.screens.push(node)
    node.details = screen.details
    node.active = true
end sub

sub Drop()
    screen = m.screens.pop()
    screen.active = false
    screen.closing = true
    m.stack.removeChild(screen)
end sub

sub Pop(_details = {} as object)
    if m.screens.count() < 2 then return
    Drop()
    screen = m.screens.peek()
    screen.visible = true
    screen.active = true
end sub

sub ChooseQuality(quality as string)
    settings = CreateObject("roRegistrySection", "settings")
    settings.write("quality", quality)
    settings.flush()
    m.global.quality = quality
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    ' Back on the first screen goes on to Roku, which closes the app.
    if press and key = "back" and m.screens.count() > 1
        Pop()
        return true
    end if
    return false
end function

' Which server this Roku uses and who is signed in. Kept in the Roku's registry, which only
' this app can read. Every function here answers with the stage the app is in:
'   connect, approval, denied, ownerSetup, accounts, signIn, unavailable or ready.

sub LoadSession()
    saved = invalid
    section = CreateObject("roRegistrySection", "volt")
    if section.exists("session") then saved = ParseJson(section.read("session"))
    if type(saved) <> "roAssociativeArray" then saved = {}
    m.saved = {
        "origin": TextOr(saved["origin"], ""), "serverName": TextOr(saved["serverName"], ""),
        "deviceId": TextOr(saved["deviceId"], ""), "clientToken": TextOr(saved["clientToken"], ""),
        "accounts": [], "userId": TextOr(saved["userId"], "")
    }
    if type(saved["accounts"]) = "roArray" then m.saved["accounts"] = saved["accounts"]
    if m.saved["deviceId"] = "" then m.saved["deviceId"] = m.device.GetRandomUUID()
    SaveSession()
end sub

sub SaveSession()
    section = CreateObject("roRegistrySection", "volt")
    section.write("session", FormatJson(m.saved))
    section.flush()
    m.top.origin = m.saved["origin"]
    m.top.serverName = TextOr(m.saved["serverName"], m.saved["origin"].replace("http://", "").replace("https://", ""))
    m.top.clientToken = m.saved["clientToken"]
    m.top.userId = m.saved["userId"]
    people = []
    for each account in m.saved["accounts"]
        people.push({ userId: account["userId"], displayName: account["displayName"] })
    end for
    m.top.accounts = people
end sub

function SessionAnswer(kind as string, details as object) as object
    if kind = "open" then return OpenServer()
    if kind = "connect" then return Connect(details.address)
    if kind = "approval" then return CheckApproval()
    if kind = "accounts" then return Accounts()
    if kind = "code" then return NewCode()
    if kind = "codeStatus" then return CodeStatus(details.secret)
    if kind = "signIn" then return SignIn(details)
    if kind = "switchTo" then return SwitchTo(details.userId, details.pin)
    if kind = "signOut" then return SignOut()
    return Problem("server")
end function

function DeviceDetails() as object
    return { "clientDeviceId": m.saved["deviceId"], "name": TextOr(m.device.GetFriendlyName(), "Roku"), "platform": "roku" }
end function

function Stage(name as string, details = {} as object) as object
    details.ok = true
    details.stage = name
    return details
end function

' What a problem before Home means for the app.
function ProblemStage(trouble as object) as object
    if trouble.kind = "signedOut"
        ForgetAccount(m.saved["userId"])
        return Accounts()
    end if
    if trouble.kind = "notApproved" then return AskForApproval(false)
    if trouble.code = "PIN_REQUIRED" then return Accounts()
    return Stage("unavailable", { message: trouble.message })
end function

' Connecting ---------------------------------------------------------------------------------

function Handshake(origin as string) as object
    result = Fetch(origin + "/api/volt/handshake?clientDeviceId=" + m.saved["deviceId"], "", invalid, {}, 8)
    if result.status < 0 then return Problem("offline")
    answer = invalid
    if result.status = 200 then answer = ParseJson(result.text)
    if type(answer) <> "roAssociativeArray" or answer.product <> "volt" then return Problem("notVolt")
    answer.ok = true
    return answer
end function

' Tries what someone typed or picked.
function Connect(text as string) as object
    candidates = ServerCandidates(text)
    if candidates.count() = 0
        return Problem("server", "Enter your server’s address, such as 192.168.1.20. Servers outside your home network need https://.")
    end if
    failure = Problem("offline")
    for each origin in candidates
        ' A token must never go to another server than the one that made it.
        token = m.top.clientToken
        if origin <> m.saved["origin"] then m.top.clientToken = ""
        answer = Handshake(origin)
        m.top.clientToken = token
        if answer.ok
            if origin <> m.saved["origin"]
                m.saved = { "origin": origin, "serverName": "", "deviceId": m.saved["deviceId"], "clientToken": "", "accounts": [], "userId": "" }
                SetAccessToken("")
            end if
            SaveSession()
            return OpenServer()
        end if
        if answer.kind = "notVolt" then failure = answer
    end for
    return failure
end function

function OpenServer(newIdentity = false as boolean) as object
    if m.saved["origin"] = "" then return Stage("connect")
    answer = Handshake(m.saved["origin"])
    if not answer.ok then return Stage("unavailable", { message: answer.message })
    if HasText(answer.serverName) and answer.serverName <> m.saved["serverName"]
        m.saved["serverName"] = answer.serverName
        SaveSession()
    end if
    if answer.clientAuthorization <> "approved" then return AskForApproval(newIdentity)
    if answer.ownerSetupRequired = true then return Stage("ownerSetup")
    if m.saved["userId"] = "" then return Accounts()
    token = AccessToken()
    if not token.ok then return ProblemStage(token)
    return Ready()
end function

' Asks the owner to let this Roku in.
function AskForApproval(newIdentity as boolean) as object
    answer = FetchGraph("RequestClientAuthorization", { "input": DeviceDetails() })
    if not answer.ok
        if answer.kind <> "notApproved" then return Stage("unavailable", { message: answer.message })
        if newIdentity then return Stage("unavailable", { message: "The server didn’t accept this Roku. Ask its owner to remove it under Server settings → Devices, then try again." })
        ' The server knows this Roku but not its token. Only a new request can prove who it is.
        m.saved["deviceId"] = m.device.GetRandomUUID()
        m.saved["clientToken"] = ""
        SaveSession()
        return AskForApproval(true)
    end if
    request = answer.data.requestClientAuthorization
    if HasText(request.clientToken)
        m.saved["clientToken"] = request.clientToken
        SaveSession()
    end if
    if request.state = "APPROVED"
        ' Let in at once, but still refused with the new token: don't go round in circles.
        if newIdentity and m.approvedBefore = true then return Stage("denied")
        m.approvedBefore = newIdentity
        return OpenServer(true)
    end if
    return ApprovalStage(request)
end function

function ApprovalStage(request as object) as object
    if request.state = "PENDING" then return Stage("approval", { code: TextOr(request.pairingCode, "") })
    return Stage("denied")
end function

function CheckApproval() as object
    answer = FetchGraph("ClientAuthorizationStatus", { "clientDeviceId": m.saved["deviceId"] })
    if not answer.ok then return answer
    request = answer.data.clientAuthorizationStatus
    if request.state = "APPROVED" then return OpenServer(true)
    return ApprovalStage(request)
end function

' Signing in ---------------------------------------------------------------------------------

function Accounts() as object
    SetAccessToken("")
    if m.saved["accounts"].count() = 0 then return Stage("signIn")
    return Stage("accounts")
end function

function Ready() as object
    ' How this person likes to watch. Not worth stopping for when it can't be read.
    choices = invalid
    answer = FetchGraph("Preferences", { "id": "volt-player", "client": "volt" }, m.accessToken)
    if answer.ok and answer.data.displayPreferences <> invalid then choices = answer.data.displayPreferences.customPrefs
    return Stage("ready", { preferences: choices })
end function

function HeaderText(text as string) as string
    ' The value stands between quotes in a header, and headers are plain ASCII.
    return CreateObject("roRegex", "[^ -~]|" + Chr(34), "").replaceAll(text, "")
end function

' A code to approve on a phone, so nobody types a password with a remote.
function NewCode() as object
    quote = Chr(34)
    device = DeviceDetails()
    header = "MediaBrowser Client=" + quote + "Volt Roku" + quote + ", Device=" + quote + TextOr(HeaderText(device["name"]), "Roku") + quote
    header = header + ", DeviceId=" + quote + device["clientDeviceId"] + quote + ", Version=" + quote + "1" + quote
    result = Fetch(m.saved["origin"] + "/QuickConnect/Initiate", "", "", { "Authorization": header })
    if result.status < 0 then return Problem("offline")
    answer = invalid
    if result.status = 200 then answer = ParseJson(result.text)
    if type(answer) <> "roAssociativeArray" then return Problem("server", "This server could not create a sign-in code.")
    return { ok: true, secret: answer["Secret"], code: answer["Code"], link: m.saved["origin"] + "/player/link?code=" + answer["Code"] }
end function

' "waiting" or "expired", or the next stage once someone approved the code.
function CodeStatus(secret as string) as object
    result = Fetch(m.saved["origin"] + "/QuickConnect/Connect?secret=" + secret, "")
    if result.status = 404 then return Stage("expired")
    answer = invalid
    if result.status = 200 then answer = ParseJson(result.text)
    ' A server that is away for a moment is not a reason to stop.
    if type(answer) <> "roAssociativeArray" or answer["Authenticated"] <> true then return Stage("waiting")
    return Adopt(FetchGraph("SignInWithQuickConnect", { "secret": secret, "device": DeviceDetails() }), "signInWithQuickConnect")
end function

function SignIn(details as object) as object
    return Adopt(FetchGraph("SignIn", { "input": {
        "username": details.username.trim(), "password": details.password, "device": DeviceDetails(),
        "pin": details.pin, "twoFactorCode": details.twoFactorCode
    } }), "signIn")
end function

function Adopt(answer as object, field as string) as object
    if not answer.ok then return answer
    KeepSignIn(answer.data[field])
    return Ready()
end function

' Refresh tokens work once, so the new one is stored before anything else happens.
sub KeepSignIn(result as object)
    account = {
        "userId": result.viewer.id, "displayName": TextOr(result.viewer.displayName, result.viewer.username), "refreshToken": result.refreshToken
    }
    known = false
    for index = 0 to m.saved["accounts"].count() - 1
        if m.saved["accounts"][index]["userId"] = account["userId"]
            m.saved["accounts"][index] = account
            known = true
        end if
    end for
    if not known then m.saved["accounts"].push(account)
    m.saved["userId"] = account["userId"]
    SaveSession()
    SetAccessToken(result.accessToken)
    ' In seconds, as milliseconds don't fit. A little early, so no request leaves with a token about to lapse.
    m.accessUntil = Left(result.accessTokenExpiresAtMs, Len(result.accessTokenExpiresAtMs) - 3).toInt() - 30
end sub

sub SetAccessToken(token as string)
    m.accessToken = token
    m.top.accessToken = token
end sub

' { ok: true, token } for the person who is signed in, renewed when it's about to end.
function AccessToken() as object
    if m.accessToken <> "" and CreateObject("roDateTime").AsSeconds() < m.accessUntil then return { ok: true, token: m.accessToken }
    return Renew(m.saved["userId"], invalid)
end function

function Renew(userId as string, pin as dynamic) as object
    refreshToken = ""
    for each account in m.saved["accounts"]
        if account["userId"] = userId then refreshToken = account["refreshToken"]
    end for
    if refreshToken = "" then return Problem("signedOut")
    answer = FetchGraph("RefreshSession", { "input": { "refreshToken": refreshToken, "pin": pin } })
    if not answer.ok
        ' A server in trouble, or one that wants a PIN, has not ended the sign-in.
        if answer.code = "UNAUTHENTICATED" then return Problem("signedOut")
        return answer
    end if
    KeepSignIn(answer.data.refreshSession)
    return { ok: true, token: m.accessToken }
end function

function SwitchTo(userId as string, pin as dynamic) as object
    answer = Renew(userId, pin)
    if answer.ok then return Ready()
    if answer.kind = "signedOut" then ForgetAccount(userId)
    return answer
end function

sub ForgetAccount(userId as string)
    kept = []
    for each account in m.saved["accounts"]
        if account["userId"] <> userId then kept.push(account)
    end for
    m.saved["accounts"] = kept
    if m.saved["userId"] = userId then m.saved["userId"] = ""
    SetAccessToken("")
    SaveSession()
end sub

function SignOut() as object
    token = AccessToken()
    if token.ok then FetchGraph("SignOut", {}, token.token)
    ForgetAccount(m.saved["userId"])
    return Accounts()
end function

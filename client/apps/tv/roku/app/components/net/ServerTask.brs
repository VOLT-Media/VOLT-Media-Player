sub init()
    m.top.functionName = "Serve"
end sub

sub Serve()
    m.device = CreateObject("roDeviceInfo")
    m.port = CreateObject("roMessagePort")
    ' Requests under way, by the identity of their transfer, and those waiting for another try.
    m.running = {}
    m.waiting = []
    m.clock = CreateObject("roTimespan")
    m.queries = {}
    SetAccessToken("")
    m.accessUntil = 0
    LoadSession()
    m.top.observeField("request", m.port)
    m.top.ready = true
    while true
        pause = 1000
        if m.waiting.count() > 0 then pause = 200
        message = wait(pause, m.port)
        if type(message) = "roSGNodeEvent"
            Handle(message.getData())
        else if type(message) = "roUrlEvent"
            Finish(message)
        end if
        TryAgain()
        DropLate()
    end while
end sub

sub Handle(request as object)
    details = request.details
    if details = invalid then details = {}
    kind = request.kind
    if kind = "graph"
        BeginGraph({ request: request, name: details.name, variables: details.variables, renewed: false })
    else if kind = "text" or kind = "type"
        patience = 0
        if details.patience <> invalid then patience = details.patience
        BeginText({ request: request, path: details.path, onlyType: kind = "type", until: m.clock.totalMilliseconds() + patience * 1000, tries: 0 })
    else
        request.answer = SessionAnswer(kind, details)
    end if
end sub

' GraphQL ------------------------------------------------------------------------------

function QueryText(name as string) as string
    if not m.queries.doesExist(name) then m.queries[name] = ReadAsciiFile("pkg:/graphql/" + name + ".graphql")
    return m.queries[name]
end function

function GraphBody(name as string, variables as dynamic) as string
    if variables = invalid then variables = {}
    return FormatJson({ "query": QueryText(name), "variables": variables })
end function

sub BeginGraph(job as object)
    token = AccessToken()
    if not token.ok
        Fail(job.request, token)
        return
    end if
    transfer = NewTransfer(m.top.origin + "/graphql", token.token)
    transfer.AddHeader("Content-Type", "application/json")
    job.transfer = transfer
    job.deadline = m.clock.totalMilliseconds() + 45000
    m.running[transfer.GetIdentity().toStr()] = job
    if not transfer.AsyncPostFromString(GraphBody(job.name, job.variables))
        m.running.delete(transfer.GetIdentity().toStr())
        Fail(job.request, Problem("offline"))
    end if
end sub

' { ok: true, data } or a problem, from what came back.
function GraphAnswer(status as integer, text as string, signedIn as boolean) as object
    if status < 0 then return Problem("offline")
    answer = ParseJson(text)
    if type(answer) <> "roAssociativeArray"
        if status = 401 then return Problem("signedOut")
        if status = 200 then return Problem("server", "This server sent an answer the app doesn’t understand. Update both.")
        return Problem("server", "The server had a problem (" + status.toStr() + "). Try again.")
    end if
    if answer.errors <> invalid and answer.errors.count() > 0
        failure = answer.errors[0]
        code = ""
        if failure.extensions <> invalid then code = TextOr(failure.extensions.code, "")
        if code = "CLIENT_NOT_AUTHORIZED" then return Problem("notApproved")
        ' Without a token this is about what was typed, such as a wrong password.
        if code = "UNAUTHENTICATED" and signedIn then return Problem("signedOut")
        return Problem("server", TextOr(failure.message, ""), code)
    end if
    if status = 401 then return Problem("signedOut")
    if answer.data = invalid then return Problem("server")
    return { ok: true, data: answer.data }
end function

' A problem, in words for the person in front of the TV.
function Problem(kind as string, message = "" as string, code = "" as string) as object
    text = message
    if kind = "offline"
        text = "Your VOLT server can’t be reached. Check that it’s on and that this Roku is on the same network."
    else if kind = "notVolt"
        text = "There’s no VOLT server at that address."
    else if kind = "notApproved"
        text = "This Roku isn’t approved on the server yet."
    else if kind = "signedOut"
        text = "You’ve been signed out. Sign in again."
    else if code = "PASSWORD_CHANGE_REQUIRED"
        text = "Choose a new password on a phone or computer first, then sign in here."
    else if code = "TWO_FACTOR_INVALID"
        text = "That two-step code isn’t right. Try the newest one."
    else if Instr(1, LCase(message), "invalid username or password") > 0
        text = "That username and password don’t match. Check both and try again."
    else if Instr(1, message, "Stopped by the server administrator") > 0
        ' Trying again by itself would defy the person who ended the stream.
        kind = "stopped"
        note = CreateObject("roRegex", "^.*Stopped by the server administrator[: .]*", "s").replace(message, "").trim()
        text = "The person who runs this server stopped it."
        if note <> "" then text = "The person who runs this server stopped it and said: “" + note + "”"
    else if text = ""
        text = "Something went wrong on the server."
    end if
    return { ok: false, kind: kind, message: text, code: code }
end function

sub Fail(request as object, trouble as object)
    request.answer = trouble
    if trouble.kind = "signedOut" or trouble.kind = "notApproved" then m.top.interrupted = trouble.kind
end sub

' Files ----------------------------------------------------------------------------------

' Subtitles and playlists, or only what type of file something is. The server may still be making them. Those
' are asked for again until they are there or `patience` runs out.
sub BeginText(job as object)
    address = FullAddress(job.path, m.top.origin)
    if not IsOnServer(address, m.top.origin)
        job.request.answer = Problem("server")
        return
    end if
    token = AccessToken()
    bearer = ""
    if token.ok then bearer = token.token
    job.transfer = NewTransfer(address, bearer)
    job.deadline = m.clock.totalMilliseconds() + 45000
    m.running[job.transfer.GetIdentity().toStr()] = job
    if job.onlyType then begun = job.transfer.AsyncHead() else begun = job.transfer.AsyncGetToString()
    if not begun
        m.running.delete(job.transfer.GetIdentity().toStr())
        job.request.answer = Problem("offline")
    end if
end sub

sub FinishText(job as object, status as integer, text as string)
    if status = 200
        job.request.answer = { ok: true, text: text }
        return
    end if
    now = m.clock.totalMilliseconds()
    final = status = 401 or status = 403 or status = 404 or status = 410
    if not final and now < job.until and not job.request.abandoned
        job.tries = job.tries + 1
        job.again = now + 500
        if job.tries > 8 then job.again = now + 2500
        m.waiting.push(job)
        return
    end if
    if status < 0
        job.request.answer = Problem("offline")
    else
        job.request.answer = Problem("server", "The server could not get this ready (" + status.toStr() + "). Try again.")
    end if
end sub

sub TryAgain()
    now = m.clock.totalMilliseconds()
    waiting = m.waiting
    m.waiting = []
    for each job in waiting
        if job.request.abandoned
            job.request = invalid
        else if job.again <= now
            BeginText(job)
        else
            m.waiting.push(job)
        end if
    end for
end sub

' Both ------------------------------------------------------------------------------------

function NewTransfer(address as string, token as string) as object
    transfer = CreateObject("roUrlTransfer")
    transfer.SetPort(m.port)
    transfer.SetUrl(address)
    transfer.RetainBodyOnError(true)
    transfer.EnableEncodings(true)
    if Left(address, 8) = "https://" then transfer.SetCertificatesFile("common:/certs/ca-bundle.crt")
    if m.top.clientToken <> "" then transfer.AddHeader("X-Volt-Client", m.top.clientToken)
    if token <> "" then transfer.AddHeader("Authorization", "Bearer " + token)
    return transfer
end function

sub Finish(event as object)
    id = event.GetSourceIdentity().toStr()
    job = m.running[id]
    if job = invalid then return
    m.running.delete(id)
    text = event.GetString()
    if job.onlyType = true then text = TextOr(event.GetResponseHeaders()["content-type"], "")
    Settle(job, event.GetResponseCode(), text)
end sub

sub Settle(job as object, status as integer, text as string)
    if job.path <> invalid
        FinishText(job, status, text)
        return
    end if
    answer = GraphAnswer(status, text, true)
    if not answer.ok and answer.kind = "signedOut" and not job.renewed
        ' The server ended the token early, for example after it restarted. Try a fresh one, once.
        job.renewed = true
        SetAccessToken("")
        BeginGraph(job)
        return
    end if
    if not answer.ok
        Fail(job.request, answer)
        return
    end if
    if job.name = "StartPlayback" and job.request.abandoned
        started = answer.data.startPlaybackForPlayable
        BeginGraph({
            request: CreateObject("roSGNode", "Request"), name: "EndPlayback", renewed: false,
            variables: { "input": { "playbackSessionId": started.session.id, "positionMs": job.variables["input"]["startPositionMs"] } }
        })
    end if
    job.request.answer = answer
    if job.name = "EndPlayback" or job.name = "SetFavorite" or job.name = "SetPlayed" then m.top.changes = m.top.changes + 1
end sub

' Roku's transfers have no time limit of their own.
sub DropLate()
    now = m.clock.totalMilliseconds()
    late = []
    for each id in m.running
        if m.running[id].deadline < now then late.push(id)
    end for
    for each id in late
        job = m.running[id]
        m.running.delete(id)
        job.transfer.AsyncCancel()
        Settle(job, -1, "")
    end for
end sub

' Waits for one answer. Only for the steps before Home and for renewing a sign-in, which
' everything else has to wait for anyway.
function Fetch(address as string, token as string, body = invalid as dynamic, headers = {} as object, seconds = 20 as integer) as object
    port = CreateObject("roMessagePort")
    transfer = NewTransfer(address, token)
    transfer.SetPort(port)
    for each name in headers
        transfer.AddHeader(name, headers[name])
    end for
    if body = invalid
        begun = transfer.AsyncGetToString()
    else
        begun = transfer.AsyncPostFromString(body)
    end if
    if begun
        event = wait(seconds * 1000, port)
        if type(event) = "roUrlEvent" then return { status: event.GetResponseCode(), text: event.GetString() }
        transfer.AsyncCancel()
    end if
    return { status: -1, text: "" }
end function

function FetchGraph(name as string, variables as object, token = "" as string) as object
    result = Fetch(m.top.origin + "/graphql", token, GraphBody(name, variables), { "Content-Type": "application/json" })
    return GraphAnswer(result.status, result.text, token <> "")
end function

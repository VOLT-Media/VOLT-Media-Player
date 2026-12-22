' Asks the server for something without holding up the screen. The answer arrives in
' the function named `callback`, as the event's data:
'   { ok: true, ... }  or  { ok: false, kind, message, code }
function Ask(kind as string, details as object, callback as string) as object
    request = CreateObject("roSGNode", "Request")
    request.kind = kind
    request.details = details
    request.observeField("answer", callback)
    m.global.server.request = request
    return request
end function

function AskGraph(name as string, variables as object, callback as string) as object
    return Ask("graph", { name: name, variables: variables }, callback)
end function

' True when the answer belongs to the newest request, not to one that was replaced.
function IsAnswerTo(event as object, request as object) as boolean
    return request <> invalid and event.getRoSGNode().isSameNode(request)
end function

function PageOf(offset as integer) as object
    return { "limit": 60, "offset": offset }
end function

sub OpenScreen(name as string, details as object)
    m.top.getScene().callFunc("Push", { name: name, details: details })
end sub

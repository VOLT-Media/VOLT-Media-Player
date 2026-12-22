sub init()
    m.top.functionName = "Search"
end sub

sub Search()
    port = CreateObject("roMessagePort")
    clock = CreateObject("roTimespan")
    addresses = []
    interfaces = CreateObject("roDeviceInfo").GetIPAddrs()
    for each name in interfaces
        addresses.append(Neighbours(interfaces[name]))
    end for
    running = {}
    count = 0
    while addresses.count() > 0 or count > 0
        while count < 24 and addresses.count() > 0
            origin = addresses.shift()
            transfer = CreateObject("roUrlTransfer")
            transfer.SetPort(port)
            transfer.SetUrl(origin + "/api/volt/handshake")
            if transfer.AsyncGetToString()
                running[transfer.GetIdentity().toStr()] = { origin: origin, transfer: transfer, deadline: clock.totalMilliseconds() + 2500 }
                count = count + 1
            end if
        end while
        event = wait(200, port)
        if type(event) = "roUrlEvent"
            id = event.GetSourceIdentity().toStr()
            job = running[id]
            if job <> invalid
                running.delete(id)
                count = count - 1
                if event.GetResponseCode() = 200
                    answer = ParseJson(event.GetString())
                    if type(answer) = "roAssociativeArray" and answer.product = "volt" then m.top.found = job.origin
                end if
            end if
        end if
        ' Most addresses belong to nobody, and nobody never answers.
        late = []
        for each id in running
            if running[id].deadline < clock.totalMilliseconds() then late.push(id)
        end for
        for each id in late
            running[id].transfer.AsyncCancel()
            running.delete(id)
            count = count - 1
        end for
    end while
    m.top.finished = true
end sub

' Where servers may be. The same rule as every VOLT app: http:// only in the home network
' or on a VPN such as Tailscale, https:// everywhere else.

function FullAddress(path as string, origin as string) as string
    if Left(path, 1) = "/" and Left(path, 2) <> "//" then return origin + path
    return path
end function

function IsOnServer(address as string, origin as string) as boolean
    return origin <> "" and Left(address, Len(origin) + 1) = origin + "/"
end function

' "http", "192.168.1.20" and 7070 from an address, or invalid when it isn't a usable one.
function SplitAddress(text as string) as object
    parts = CreateObject("roRegex", "^(?:(https?)://)?([a-z0-9.-]+|\[[0-9a-f:.]+\])(?::([0-9]{1,5}))?(?:/|/player/?)?$", "i").match(text.trim())
    if parts.count() < 3 then return invalid
    host = LCase(parts[2])
    if Right(host, 1) = "." then host = Left(host, Len(host) - 1)
    if host = "" then return invalid
    port = 0
    if parts.count() > 3 and parts[3] <> "" then port = parts[3].toInt()
    if port > 65535 then return invalid
    return { scheme: LCase(parts[1]), host: host, port: port }
end function

function Ip4Numbers(host as string) as object
    if not CreateObject("roRegex", "^[0-9]{1,3}(\.[0-9]{1,3}){3}$", "").isMatch(host) then return invalid
    numbers = []
    for each part in host.split(".")
        number = part.toInt()
        if number > 255 then return invalid
        numbers.push(number)
    end for
    return numbers
end function

function IsHomeNetwork(host as string) as boolean
    ip = Ip4Numbers(host)
    if ip <> invalid
        if ip[0] = 10 or (ip[0] = 172 and ip[1] >= 16 and ip[1] <= 31) or (ip[0] = 192 and ip[1] = 168) then return true
        return (ip[0] = 169 and ip[1] = 254) or (ip[0] = 100 and ip[1] >= 64 and ip[1] <= 127)
    end if
    if Left(host, 1) = "[" then return CreateObject("roRegex", "^\[(f[cd]|fe[89ab])", "").isMatch(host)
    if Instr(1, host, ".") = 0 then return true
    return CreateObject("roRegex", "\.(local|lan|home\.arpa|internal)$", "").isMatch(host)
end function

' The servers that a typed address could mean, likeliest first. Empty when it can't be one.
' People rarely know about ports, so VOLT's own is tried as well.
function ServerCandidates(text as string) as object
    parts = SplitAddress(text)
    if parts = invalid then return []
    home = IsHomeNetwork(parts.host)
    if parts.scheme = "http" and not home then return []
    if parts.port > 0
        ending = ":" + parts.port.toStr()
        if (parts.scheme = "https" and parts.port = 443) or (parts.scheme = "http" and parts.port = 80) then ending = ""
        if parts.scheme <> "" then return [parts.scheme + "://" + parts.host + ending]
        found = ["https://" + parts.host + ending]
        if home then found.unshift("http://" + parts.host + ending)
        return found
    end if
    if parts.scheme = "https" or not home then return ["https://" + parts.host, "https://" + parts.host + ":7070"]
    found = ["http://" + parts.host + ":7070", "http://" + parts.host]
    if parts.scheme = "" then found.push("https://" + parts.host)
    return found
end function

' Every address beside this Roku's own in the home network.
function Neighbours(ip as string) as object
    numbers = Ip4Numbers(ip)
    found = []
    if numbers = invalid or not IsHomeNetwork(ip) then return found
    network = numbers[0].toStr() + "." + numbers[1].toStr() + "." + numbers[2].toStr() + "."
    for last = 1 to 254
        if last <> numbers[3] then found.push("http://" + network + last.toStr() + ":7070")
    end for
    return found
end function

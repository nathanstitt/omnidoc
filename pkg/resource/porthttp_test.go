package resource

// Differential cases for the Rust port (rust/crates/resource, http.rs, and
// rust/crates/gostd, url.rs): url.Parse, ResolveReference and String on
// pairs of URLs; the proxy that httpproxy selects from the environment
// variables; and HTTPLoader.Load against two test servers. It runs only
// when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/resource -run TestRecordHTTP
//
// The routes of the servers are in portHTTPHandler; the Rust test serves the
// same routes. In the recorded text, the addresses of the servers are $SRV,
// $SRV2 (127.0.0.1) and $LOCAL (localhost, the port of $SRV).

import (
	"bytes"
	"compress/gzip"
	"encoding/binary"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"golang.org/x/net/http/httpproxy"
)

var portURLBases = []string{
	"http://a/b/c/d;p?q",
	"https://user:pw@h.example:8443/dir/page.html?x=1#f",
	"http://h", "http://h/", "https://h/a%2Fb/c", "http://[::1]:8080/x/y",
	"data:text/plain,abc", "mailto:a@b", "/rel/path", "", "x:/a/b",
}

var portURLRefs = []string{
	"", ".", "..", "./", "../", "g", "./g", "../g", "../../../../g", "/g", "//g", "//other/x", "?q", "#f", "g?y#s",
	"g;x=1/../y", "http://x/y", "HTTP://X/Y", "mailto:x@y", "data:,x", "%zz", "a b", "a%20b", "a%2fb", "/%2e%2e/x",
	"/a/./b/../c/", "//u:p@other/", "https://other:99999/", "http://a:b/", "http://[::1/", "http://[1.2.3.4]/",
	"http://[fe80::1%25en0]/", "http://[fe80::1%en0]/", "http://[::ffff:1.2.3.4]/", "http://[1::2::3]/",
	"http://[12345::]/", "http://[1:2:3:4:5:6:7:8:9]/", "http://[::1.2.3]/", "http://[::01.2.3.4]/", "http://[]/",
	"http://[1:2]/", "http://x[1]/", "http://h:1:2/", "http://h:/", ":x", "1:x", "a:b/c", "./a:b", "a\x01b",
	"http://ü.example/ä?ö#ü", "http://%41/", "http://%c3%bc/", "http://a%2Fb/", "//", "///x", "?", "#", "x?",
	"x?y?", "http://user@h/", "http://:pw@h/", "http://u:@h/", "http://a@b@h/", "http://u%zz@h/", "http://u p@h/",
	"http://u%40x:p%3A@h/", "file:///etc/passwd", "*", "http://h/?a=b&c=%zz", "#%zz", "#a%20b", "#a b",
	"#a!(b)*", "g#%41", "%41%2F", "http://h/%7e%7E", "http://h/a?b#c?d", "javascript:alert(1)", "\\\\h\\x",
	"http://h:80", "http://h:8a/", "HtTpS://h/", "g+:x", "-g:x", ".g:x",
	"http://[1:2:3:4:5:6:7:1.2.3.4]/", "http://[::1:2:3:4:5:6:7:1.2.3.4]/", "http://[1:2:3:4:5:6:7:8%25]/",
	"http://[1;2::]/", "http://[1:]/", "http://[::1x]/", "http://[1:2:3:4::5:6:7:8]/", "http://[%25en0]/",
	"http://[::1.2.3.256]/", "http://[::1.2.3.4.5]/", "http://[::1.2..3]/", "http://[::1.2.3.4a]/",
	"http://[::.1.2.3]/", "http://[::1.2.3.]/", "http://[::ffff:1.2.3.4]:8080/", "http://[::1]:x/",
	"http://[::1]x/", "http://[fe80::1%25%65n0]/", "http://[fe80::1%25%00]/", "http://[fe80::1%25a%20b]/",
	"http://h%00/", "http://h%41/", "http://h%c3%bc/", "http://h%zz/", "http://h<b>/", "http://h b/",
	"http://u:p:q@h/", "http://u@h@i/", "http://[::1]%41/", "http://[fe80::1%25en0]:80/a",
	"~user/x", "a%3Fb", "x:/y", ".//g", "..//g", "a%7e~",
}

// portProxyEnvs are HTTP_PROXY, HTTPS_PROXY, NO_PROXY and CGI.
var portProxyEnvs = [][4]string{
	{"", "", "", ""},
	{"http://proxy:3128", "", "", ""},
	{"", "https://sp:8443", "", ""},
	{"proxy:3128", "sp", "", ""},
	{"http://u:p@proxy:3128", "socks5://s:1080", "", ""},
	{"http://proxy:3128", "http://proxy:3128", "*", ""},
	{"http://proxy:3128", "http://proxy:3128", "example.com, .internal ,10.0.0.0/8,[::1]:80,192.168.1.1,h:8080,*.wild", ""},
	{"http://proxy:3128", "", "", "1"},
	{"%zz", "http://[::1", "", ""},
	{"http://proxy:3128", "http://proxy:3128", "EXAMPLE.COM:443", ""},
	{"http://proxy:3128", "http://proxy:3128", "10.0.0.0/33,::/0", ""},
	{"http://proxy:3128", "http://proxy:3128", "10.9.9.9:8080,[::2]:8080", ""},
}

var portProxyURLs = []string{
	"http://example.com/", "https://example.com/", "http://sub.example.com:8080/", "http://notexample.com/",
	"http://x.internal/", "http://internal/", "http://10.1.2.3/", "http://11.1.2.3/", "http://[::1]/",
	"http://[::1]:80/", "http://localhost:9/", "http://127.0.0.1/", "http://127.9.9.9/", "http://192.168.1.1/",
	"http://h:8080/", "http://h/", "http://a.wild/", "https://wild/", "ftp://example.com/", "http://[::2]/",
	"http://10.9.9.9/", "http://10.9.9.9:8080/", "http://[::2]:8080/", "http://10.0.0.1/",
}

// portHTTPLoads are the loads: the base URL (with $SRV, $SRV2, $LOCAL),
// the reference, and MaxBytes.
type portHTTPLoad struct {
	base, ref string
	max       int64
}

func portHTTPLoads() []portHTTPLoad {
	var loads []portHTTPLoad
	add := func(base string, max int64, refs ...string) {
		for _, r := range refs {
			loads = append(loads, portHTTPLoad{base, r, max})
		}
	}
	b1 := "http://$SRV/page.html"
	add(b1, 0, "", "dir/style.css", "dir/img.png", "noct", "/dir/../noct", "status/404", "status/500",
		"status/204", "status/201", "status/299", "status/300", "status/304", "status/400", "status/410",
		"r/1", "r/10", "r/11", "r301", "r303", "r307", "r308", "rel-redirect", "redirect-srv2",
		"redirect-local", "redirect-nowhere", "redirect-bad", "redirect-mailto", "echo-auth", "auth", "big?n=10",
		"gzip", "echo-path/a%20b/c?x=y&z", "echo-path/ü", "echo-path/a b", "chunked", "lying-length",
		"data:text/plain;base64,aGk=", "data:,a%20b", "data:bad", "mailto:x@y", "ftp://h/x", "%zz",
		"http://127.0.0.1:1/x", "https://$SRV/page.html", "//$SRV2/echo-auth", "http://$LOCAL/page.html",
		"empty-200", "#frag", "?q=1")
	add(b1, 10, "big?n=10", "big?n=11", "gzip")
	add(b1, 9, "big?n=10")
	add(b1, -1, "big?n=10")
	b2 := "http://user:pw@$SRV/page.html"
	add(b2, 0, "auth", "echo-auth", "redirect-srv2", "redirect-local", "//$SRV2/echo-auth",
		"http://$LOCAL/echo-auth", "status/404?token=secret", "r/11?token=s", "http://127.0.0.1:1/x?token=s",
		"http://other:pw2@$SRV/echo-auth")
	add("http://user@$SRV/page.html", 0, "echo-auth", "auth")
	add("http://us%40er:p%3Aw@$SRV/page.html", 0, "echo-auth")
	add("http://$SRV/page.html?token=abc#frag", 0, "", "status/500", "dir/style.css")
	add("http://$SRV/dir/", 0, "style.css", "../page.html", "./", "")
	return loads
}

// portGzipBody is the body of /gzip, compressed.
func portGzipBody() []byte {
	var b bytes.Buffer
	zw := gzip.NewWriter(&b)
	_, _ = zw.Write([]byte("hello gzip"))
	_ = zw.Close()
	return b.Bytes()
}

// portHTTPHandler serves the routes of the recorded loads. srv2 and local
// are the base URLs of the second server and of this one by the name
// localhost.
func portHTTPHandler(srv2, local *string) http.Handler {
	gz := portGzipBody()
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		p := r.URL.Path
		text := func(code int, ct, body string) {
			if ct != "" {
				h.Set("Content-Type", ct)
			} else {
				h["Content-Type"] = nil
			}
			h.Set("Content-Length", strconv.Itoa(len(body)))
			w.WriteHeader(code)
			_, _ = w.Write([]byte(body))
		}
		redirect := func(code int, loc string) {
			h.Set("Location", loc)
			text(code, "text/plain", "moved")
		}
		switch {
		case p == "/page.html":
			text(200, "text/html; charset=utf-8", "<p>page</p>")
		case p == "/dir/style.css":
			text(200, "text/css", "p{color:red}")
		case p == "/dir/img.png":
			text(200, "image/png", "\x89PNG\r\n\x1a\nfake")
		case p == "/noct":
			text(200, "", "raw")
		case p == "/empty-200":
			text(200, "text/plain", "")
		case strings.HasPrefix(p, "/status/"):
			code, _ := strconv.Atoi(p[len("/status/"):])
			if code == 204 || code == 304 {
				h["Content-Type"] = nil
				w.WriteHeader(code)
				return
			}
			text(code, "text/plain", "status")
		case strings.HasPrefix(p, "/r/"):
			n, _ := strconv.Atoi(p[len("/r/"):])
			if n == 0 {
				text(200, "text/plain", "end")
				return
			}
			loc := "/r/" + strconv.Itoa(n-1)
			if r.URL.RawQuery != "" {
				loc += "?" + r.URL.RawQuery
			}
			redirect(302, loc)
		case p == "/r301" || p == "/r303" || p == "/r307" || p == "/r308":
			code, _ := strconv.Atoi(p[2:])
			redirect(code, "/page.html")
		case p == "/rel-redirect":
			redirect(302, "dir/style.css")
		case p == "/redirect-srv2":
			redirect(302, *srv2+"/echo-auth")
		case p == "/redirect-local":
			redirect(302, *local+"/echo-auth")
		case p == "/redirect-nowhere":
			h["Location"] = nil
			text(302, "text/plain", "no location")
		case p == "/redirect-bad":
			redirect(302, "http://[::1/x")
		case p == "/redirect-mailto":
			redirect(302, "mailto:x@y")
		case p == "/echo-auth":
			a := r.Header.Get("Authorization")
			if a == "" {
				a = "none"
			}
			text(200, "text/plain", a)
		case p == "/auth":
			if u, pw, ok := r.BasicAuth(); ok && u == "user" && pw == "pw" {
				text(200, "text/plain", "secret")
				return
			}
			text(401, "text/plain", "no")
		case p == "/big":
			n, _ := strconv.Atoi(r.URL.Query().Get("n"))
			text(200, "text/plain", strings.Repeat("x", n))
		case p == "/gzip":
			h.Set("Content-Encoding", "gzip")
			h.Set("Content-Type", "text/plain")
			h.Set("Content-Length", strconv.Itoa(len(gz)))
			w.WriteHeader(200)
			_, _ = w.Write(gz)
		case strings.HasPrefix(p, "/echo-path/"):
			text(200, "text/plain", r.RequestURI)
		case p == "/chunked":
			h.Set("Content-Type", "text/plain")
			w.WriteHeader(200)
			_, _ = w.Write([]byte("chun"))
			w.(http.Flusher).Flush()
			_, _ = w.Write([]byte("ked"))
		case p == "/lying-length":
			conn, buf, err := w.(http.Hijacker).Hijack()
			if err != nil {
				return
			}
			_, _ = buf.WriteString("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 100\r\n\r\nshort")
			_ = buf.Flush()
			_ = conn.Close()
		default:
			text(404, "text/plain", "not here")
		}
	})
}

func TestRecordHTTP(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the HTTP cases for the Rust port")
	}
	var buf bytes.Buffer
	put := func(v any) { _ = binary.Write(&buf, binary.LittleEndian, v) }
	str := func(s string) {
		put(uint32(len(s)))
		buf.WriteString(s)
	}
	buf.WriteString("ODHTTP1\x00")

	// URLs.
	put(uint32(len(portURLBases) * len(portURLRefs)))
	for _, b := range portURLBases {
		for _, r := range portURLRefs {
			str(b)
			str(r)
			str(portURLTranscript(b, r))
		}
	}

	// Proxies.
	put(uint32(len(portProxyEnvs) * len(portProxyURLs)))
	for _, env := range portProxyEnvs {
		cfg := httpproxy.Config{HTTPProxy: env[0], HTTPSProxy: env[1], NoProxy: env[2], CGI: env[3] != ""}
		f := cfg.ProxyFunc()
		for _, raw := range portProxyURLs {
			for _, e := range env {
				str(e)
			}
			str(raw)
			u, err := url.Parse(raw)
			if err != nil {
				t.Fatal(err)
			}
			p, err := f(u)
			switch {
			case err != nil:
				str("error " + err.Error())
			case p == nil:
				str("none")
			default:
				str(p.String())
			}
		}
	}

	// Loads.
	var srv2URL, localURL string
	srv := httptest.NewServer(portHTTPHandler(&srv2URL, &localURL))
	defer srv.Close()
	srv2 := httptest.NewServer(portHTTPHandler(&srv2URL, &localURL))
	defer srv2.Close()
	srv2URL = srv2.URL
	_, port, _ := net.SplitHostPort(strings.TrimPrefix(srv.URL, "http://"))
	localURL = "http://localhost:" + port
	host := strings.TrimPrefix(srv.URL, "http://")
	host2 := strings.TrimPrefix(srv2.URL, "http://")
	expand := strings.NewReplacer("$SRV2", host2, "$SRV", host, "$LOCAL", "localhost:"+port)
	mask := strings.NewReplacer(host2, "$SRV2", host, "$SRV", "localhost:"+port, "$LOCAL")
	str(string(portGzipBody()))
	loads := portHTTPLoads()
	put(uint32(len(loads)))
	for _, l := range loads {
		str(l.base)
		str(l.ref)
		put(l.max)
		base, err := url.Parse(expand.Replace(l.base))
		if err != nil {
			t.Fatal(err)
		}
		data, ct, err := HTTPLoader{Base: base, MaxBytes: l.max}.Load(t.Context(), expand.Replace(l.ref))
		put(err == nil)
		if err != nil {
			put(errors.Is(err, ErrNotFound))
			str(mask.Replace(err.Error()))
			continue
		}
		str(string(data))
		str(ct)
	}

	if err := os.WriteFile(filepath.Join(dir, "http-cases.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("http-cases.bin: %d URL pairs, %d proxy cases, %d loads",
		len(portURLBases)*len(portURLRefs), len(portProxyEnvs)*len(portProxyURLs), len(loads))
}

// portURLTranscript is the result of parsing a base and a reference and
// resolving the reference against the base.
func portURLTranscript(base, ref string) string {
	var b strings.Builder
	parts := func(name string, u *url.URL) {
		fmt.Fprintf(&b, "%s %s\n", name, u.String())
		fmt.Fprintf(&b, "  scheme=%q opaque=%q host=%q path=%q rawpath=%q query=%q force=%v frag=%q rawfrag=%q omit=%v escaped=%q\n",
			u.Scheme, u.Opaque, u.Host, u.Path, u.RawPath, u.RawQuery, u.ForceQuery, u.Fragment, u.RawFragment, u.OmitHost, u.EscapedPath())
		if u.User != nil {
			pw, set := u.User.Password()
			fmt.Fprintf(&b, "  user=%q password=%q set=%v\n", u.User.Username(), pw, set)
		}
	}
	bu, err := url.Parse(base)
	if err != nil {
		fmt.Fprintf(&b, "base error %s\n", err)
	} else {
		parts("base", bu)
	}
	ru, err := url.Parse(ref)
	if err != nil {
		fmt.Fprintf(&b, "ref error %s\n", err)
	} else {
		parts("ref", ru)
	}
	if bu != nil && ru != nil {
		res := bu.ResolveReference(ru)
		parts("resolved", res)
		fmt.Fprintf(&b, "redact %s\n", redact(res))
	}
	return b.String()
}

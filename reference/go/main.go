// AttoRMQ reference transport, not a native AttoLang implementation.
// This server is for local AMQP 0-9-1 compatibility experiments only.
package main

import (
	"flag"
	"fmt"
	"log"
	"net"
)

func main() {
	addr := flag.String("listen", "127.0.0.1:5672", "loopback listener for test-only AMQP reference")
	flag.Parse()
	host, _, err := net.SplitHostPort(*addr)
	if err != nil {
		log.Fatal(err)
	}
	// A hostname may be resolved through a modified hosts file or DNS.
	// This insecure reference process must bind only a literal loopback IP.
	ip := net.ParseIP(host)
	if ip == nil || !ip.IsLoopback() {
		log.Fatal("refusing non-literal-loopback bind: reference server has no TLS, storage, or production authz")
	}
	listener, err := net.Listen("tcp", *addr)
	if err != nil {
		log.Fatal(err)
	}
	defer listener.Close()
	// Machine-readable, single-line readiness signal for the independent Rust TCP suite.
	fmt.Printf("AMQP_LISTEN=%s\n", listener.Addr().String())
	log.Printf("AttoRMQ reference listening on %s (NON-PRODUCTION, volatile classic queues only)", listener.Addr())
	b := newBroker()
	limit := make(chan struct{}, 128)
	for {
		sock, err := listener.Accept()
		if err != nil {
			log.Printf("accept: %v", err)
			continue
		}
		select {
		case limit <- struct{}{}:
			go func() { defer func() { <-limit }(); b.serve(sock) }()
		default:
			_ = sock.Close()
		}
	}
}

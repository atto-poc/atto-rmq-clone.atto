// Pure Go goroutine-per-connection AMQP preface comparator, not a broker.
package main
import ("io"; "net"; "log"; "errors")
var header = []byte{'A','M','Q','P',0,0,9,1}
var start = []byte{1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0, 5, 101, 110, 95, 85, 83, 206}
func handle(conn net.Conn) error {
  defer conn.Close()
  var h [8]byte
  if _, err := io.ReadFull(conn,h[:]); err != nil {return err}
  for i, x := range h {if x != header[i] {return errors.New("invalid AMQP preface")}}
  _, err := conn.Write(start)
  return err
}
func main() {
  ln,err:=net.Listen("tcp4","127.0.0.1:15680"); if err!=nil {log.Fatal(err)}
  defer ln.Close()
  for i:=0;i<450;i++ {
    conn,err:=ln.Accept();if err!=nil {log.Fatal(err)}
    done:=make(chan error,1)
    go func(){done<-handle(conn)}()
    if err:= <-done;err!=nil {log.Fatal(err)}
  }
}

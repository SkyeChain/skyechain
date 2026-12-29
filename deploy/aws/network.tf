data "aws_availability_zones" "open" {
  state = "available"
}

resource "aws_vpc" "node" {
  cidr_block           = "10.77.0.0/24"
  enable_dns_hostnames = true
  tags                 = { Name = var.name }
}

resource "aws_internet_gateway" "node" {
  vpc_id = aws_vpc.node.id
  tags   = { Name = var.name }
}

resource "aws_subnet" "node" {
  vpc_id            = aws_vpc.node.id
  cidr_block        = "10.77.0.0/26"
  availability_zone = data.aws_availability_zones.open.names[0]
  tags              = { Name = var.name }

  lifecycle {
    ignore_changes = [availability_zone] # the disk cannot follow it
  }
}

resource "aws_route_table" "node" {
  vpc_id = aws_vpc.node.id
  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.node.id
  }
  tags = { Name = var.name }
}

resource "aws_route_table_association" "node" {
  subnet_id      = aws_subnet.node.id
  route_table_id = aws_route_table.node.id
}

resource "aws_security_group" "node" {
  name        = var.name
  description = "Players and other nodes"
  vpc_id      = aws_vpc.node.id
}

# Open to everyone on purpose: any player may join through this node. There is no SSH.
resource "aws_vpc_security_group_ingress_rule" "players" {
  security_group_id = aws_security_group.node.id
  description       = "Peer-to-peer and welcome ports"
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "tcp"
  from_port         = 26656
  to_port           = 26657
}

resource "aws_vpc_security_group_egress_rule" "all" {
  security_group_id = aws_security_group.node.id
  description       = "Other nodes may use any port"
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "-1"
}

resource "aws_eip" "node" {
  domain = "vpc"
  tags   = { Name = var.name }
}

resource "aws_eip_association" "node" {
  allocation_id = aws_eip.node.id
  instance_id   = aws_instance.node.id
}
